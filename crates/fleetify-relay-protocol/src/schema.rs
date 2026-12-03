//! The wire schema: the messages two ends exchange inside the channel.
//!
//! Everything here is schema 1, which protocol version 1 carries. A later
//! schema adds fields and variants under new numbers and never changes or
//! reuses an old one. Each field's definition fixes its number, its type and
//! its must-understand bit (`M` below, and in `docs/RELAY_PROTOCOL.md`):
//!
//! - A receiver that meets a field or union variant it doesn't know ignores
//!   it, unless its must-understand bit is set: then it denies the message.
//!   The variants of a call ([`CallBody`], [`CommandOp`]) and of a reply
//!   ([`ReplyBody`], [`CommandOutcome`]) are never ignored, whatever their
//!   bit, since a call can't be half carried out and a caller waits for its
//!   answer.
//! - A *closed* enum ([`Decision`]) denies a value it doesn't know. An *open*
//!   enum keeps it as `Unknown`, which changes nothing the receiver may do:
//!   an unknown [`Access`] grants nothing.
//!
//! The schema is not the desktop's internal event type: it is the contract
//! between two separately updated programs, and it changes only as above.

use crate::codec::{
    malformed, required, ClosedEnum, DecodeError, Field, OpenEnum, Reader, Wire, Writer,
};

/// The schema version protocol version 1 carries.
pub const SCHEMA_VERSION: u16 = 1;

/// The most sessions one [`SessionPage`] holds.
pub const MAX_PAGE_SESSIONS: usize = 500;

/// The longest paging cursor, in bytes.
pub const MAX_CURSOR_LEN: usize = 256;

/// The longest event chain hash, in bytes.
pub const MAX_CHAIN_HASH_LEN: usize = 64;

macro_rules! open_enum {
    (
        $(#[$meta:meta])*
        pub enum $name:ident {
            $($(#[$vmeta:meta])* $variant:ident = $value:literal,)+
        }
    ) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum $name {
            $($(#[$vmeta])* $variant,)+
            /// A value this version doesn't know.
            Unknown(u64),
        }

        impl OpenEnum for $name {
            fn to_wire(&self) -> u64 {
                match self {
                    $(Self::$variant => $value,)+
                    Self::Unknown(value) => *value,
                }
            }

            fn from_wire(value: u64) -> Self {
                match value {
                    $($value => Self::$variant,)+
                    other => Self::Unknown(other),
                }
            }
        }
    };
}

macro_rules! closed_enum {
    (
        $(#[$meta:meta])*
        pub enum $name:ident {
            $($(#[$vmeta:meta])* $variant:ident = $value:literal,)+
        }
    ) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum $name {
            $($(#[$vmeta])* $variant,)+
        }

        impl ClosedEnum for $name {
            fn to_wire(&self) -> u64 {
                match self {
                    $(Self::$variant => $value,)+
                }
            }

            fn from_wire(value: u64) -> Option<Self> {
                match value {
                    $($value => Some(Self::$variant),)+
                    _ => None,
                }
            }
        }
    };
}

/// Reads a union: exactly one field, which `pick` turns into the variant.
fn one_variant<'a, T>(
    r: &mut Reader<'a>,
    ty: &'static str,
    pick: impl FnOnce(Field<'a>) -> Result<T, DecodeError>,
) -> Result<T, DecodeError> {
    let field = r
        .next_field()?
        .ok_or_else(|| malformed(ty, "a union holds no variant"))?;
    let value = pick(field)?;
    if r.next_field()?.is_some() {
        return Err(malformed(ty, "a union holds more than one variant"));
    }
    Ok(value)
}

// ---------------------------------------------------------------------------
// Shared values
// ---------------------------------------------------------------------------

/// A place in a session's event log. `seq` counts up from 1 over the
/// session's life; `epoch` goes up when the host drops records a receiver
/// may have seen, and a position from an older epoch can't be continued
/// from.
///
/// | # | Field | Type | M |
/// |---|-------|------|---|
/// | 1 | epoch | uint | M |
/// | 2 | seq   | uint | M |
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Position {
    pub epoch: u64,
    pub seq: u64,
}

impl Wire for Position {
    const NAME: &'static str = "Position";

    fn encode_fields(&self, w: &mut Writer) {
        w.uint(1, true, self.epoch);
        w.uint(2, true, self.seq);
    }

    fn decode_fields(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        let (mut epoch, mut seq) = (None, None);
        while let Some(f) = r.next_field()? {
            match f.number {
                1 => epoch = Some(f.uint(true)?),
                2 => seq = Some(f.uint(true)?),
                _ => f.skip_unknown()?,
            }
        }
        Ok(Self {
            epoch: required(epoch, Self::NAME, 1)?,
            seq: required(seq, Self::NAME, 2)?,
        })
    }
}

open_enum! {
    /// A session's state: `queued → preparing → running ⇄ waiting_approval →
    /// idle`, and the states beside that path.
    pub enum SessionState {
        Queued = 1,
        Preparing = 2,
        Running = 3,
        WaitingApproval = 4,
        Idle = 5,
        /// A prompt waited too long; the turn's slot is freed, and the prompt
        /// can still be answered.
        Parked = 6,
        /// The turn's process died; the session can go on.
        Interrupted = 7,
        /// A limit set on the host ended the turn.
        Capped = 8,
        Stopped = 9,
        Failed = 10,
        Archived = 11,
    }
}

open_enum! {
    /// Where a failed turn failed.
    pub enum FailStage {
        Preparing = 1,
        Environment = 2,
        Container = 3,
        Agent = 4,
        Push = 5,
    }
}

open_enum! {
    /// What the receiver of a session may do in it. An unknown value grants
    /// nothing: the receiver may watch, and sends no command.
    pub enum Access {
        /// Drives the session: sends, answers, interrupts and stops.
        Owner = 1,
        /// Sends and answers prompts in a session someone else owns.
        Collaborator = 2,
        /// Watches only.
        Watcher = 3,
    }
}

impl Access {
    /// Whether this access lets its holder send messages and answer prompts.
    pub fn may_write(self) -> bool {
        matches!(self, Self::Owner | Self::Collaborator)
    }

    /// Whether this access lets its holder interrupt or stop the session.
    pub fn may_stop(self) -> bool {
        matches!(self, Self::Owner)
    }
}

closed_enum! {
    /// The answer to a prompt. Closed: an answer this version can't read is
    /// never guessed at.
    pub enum Decision {
        Allow = 1,
        Deny = 2,
    }
}

open_enum! {
    /// Why a call failed, or a channel closed.
    pub enum ErrorCode {
        /// The message held something this version must understand and
        /// doesn't, or the sender isn't allowed what it asked.
        Denied = 1,
        /// The message broke the encoding.
        Malformed = 2,
        /// No such session.
        NotFound = 3,
        /// The sender's access doesn't allow it.
        Forbidden = 4,
        /// The receiver lacks a capability the call needs.
        Unsupported = 5,
        /// Try again later.
        Busy = 6,
        /// The receiver failed.
        Internal = 7,
    }
}

open_enum! {
    /// Why a command was refused.
    pub enum RejectReason {
        /// It arrived after its expiry.
        Expired = 1,
        /// It names an owner epoch other than the session's.
        StaleOwner = 2,
        /// It answers a prompt that isn't open.
        UnknownPrompt = 3,
        /// It answers a prompt with the digest of another request.
        DigestMismatch = 4,
        /// The session wasn't ready to take it; it can be sent again.
        NotReady = 5,
        /// The sender's access doesn't allow it.
        Forbidden = 6,
    }
}

open_enum! {
    /// Which stream of text a chunk belongs to.
    pub enum TextStream {
        Assistant = 1,
        Thinking = 2,
    }
}

open_enum! {
    /// What kind of command a [`CommandAccepted`] event records.
    pub enum CommandKind {
        Send = 1,
        Interrupt = 2,
        Stop = 3,
        Answer = 4,
    }
}

open_enum! {
    /// How much a notice matters.
    pub enum NoticeLevel {
        Info = 1,
        Warning = 2,
        Error = 3,
    }
}

/// Optional features an end supports, as bits. Unknown bits are kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct CapabilityFlags(pub u64);

impl CapabilityFlags {
    /// No capability.
    pub const NONE: Self = Self(0);
    /// Approval prompts: the host sends [`EventBody::PromptOpened`] and takes
    /// [`CommandOp::Answer`]; the desktop shows and answers them.
    pub const PROMPTS: Self = Self(1 << 0);
    /// Events carry [`SessionEvent::chain_hash`], and the receiver checks it.
    pub const CHAIN_HASH: Self = Self(1 << 1);
    /// [`OpenSession::resume_from`] is honoured.
    pub const RESUME: Self = Self(1 << 2);
    /// Every capability schema 1 defines.
    pub const ALL_V1: Self = Self(0b111);

    /// Whether every bit of `other` is set here.
    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    /// The bits of `self` that `other` lacks.
    pub const fn without(self, other: Self) -> Self {
        Self(self.0 & !other.0)
    }

    /// Whether no bit is set.
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }
}

impl std::ops::BitOr for CapabilityFlags {
    type Output = Self;

    fn bitor(self, rhs: Self) -> Self {
        Self(self.0 | rhs.0)
    }
}

// ---------------------------------------------------------------------------
// The top level
// ---------------------------------------------------------------------------

/// One message of the schema. Each end's first message is
/// [`Message::Capabilities`].
///
/// | # | Variant      | Type             | M |
/// |---|--------------|------------------|---|
/// | 1 | capabilities | [`Capabilities`] | M |
/// | 2 | call         | [`Call`]         | M |
/// | 3 | reply        | [`Reply`]        | M |
/// | 4 | event        | [`SessionEvent`] | M |
/// | 5 | close        | [`Close`]        | M |
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Message {
    Capabilities(Capabilities),
    Call(Call),
    Reply(Reply),
    Event(SessionEvent),
    Close(Close),
    /// A variant this version doesn't know, sent as safe to ignore. Encoding
    /// it writes an empty variant with that number.
    Unknown(u32),
}

impl Message {
    /// The message's bytes.
    pub fn encode(&self) -> Vec<u8> {
        crate::codec::encode(self)
    }

    /// The message in `bytes`.
    pub fn decode(bytes: &[u8]) -> Result<Self, DecodeError> {
        crate::codec::decode(bytes)
    }
}

impl Wire for Message {
    const NAME: &'static str = "Message";

    fn encode_fields(&self, w: &mut Writer) {
        match self {
            Self::Capabilities(v) => w.message(1, true, v),
            Self::Call(v) => w.message(2, true, v),
            Self::Reply(v) => w.message(3, true, v),
            Self::Event(v) => w.message(4, true, v),
            Self::Close(v) => w.message(5, true, v),
            Self::Unknown(number) => w.empty(*number, false),
        }
    }

    fn decode_fields(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        one_variant(r, Self::NAME, |f| {
            Ok(match f.number {
                1 => Self::Capabilities(f.message(true)?),
                2 => Self::Call(f.message(true)?),
                3 => Self::Reply(f.message(true)?),
                4 => Self::Event(f.message(true)?),
                5 => Self::Close(f.message(true)?),
                number => {
                    f.skip_unknown()?;
                    Self::Unknown(number)
                }
            })
        })
    }
}

/// What an end supports and what it requires of the other. A receiver that
/// lacks a required capability closes the channel with
/// [`ErrorCode::Unsupported`]; so does one that meets a required bit it
/// doesn't know.
///
/// | # | Field     | Type   | M |
/// |---|-----------|--------|---|
/// | 1 | supported | uint   | M |
/// | 2 | required  | uint   | M |
/// | 3 | software  | string |   |
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Capabilities {
    pub supported: CapabilityFlags,
    pub required: CapabilityFlags,
    /// The sender's name and version, for diagnostics only.
    pub software: Option<String>,
}

impl Wire for Capabilities {
    const NAME: &'static str = "Capabilities";

    fn encode_fields(&self, w: &mut Writer) {
        w.uint(1, true, self.supported.0);
        w.uint(2, true, self.required.0);
        w.opt_str(3, false, self.software.as_deref());
    }

    fn decode_fields(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        let (mut supported, mut required_, mut software) = (None, None, None);
        while let Some(f) = r.next_field()? {
            match f.number {
                1 => supported = Some(f.uint(true)?),
                2 => required_ = Some(f.uint(true)?),
                3 => software = Some(f.string(false)?),
                _ => f.skip_unknown()?,
            }
        }
        Ok(Self {
            supported: CapabilityFlags(required(supported, Self::NAME, 1)?),
            required: CapabilityFlags(required(required_, Self::NAME, 2)?),
            software,
        })
    }
}

/// The last message before an end closes the channel.
///
/// | # | Field   | Type          | M |
/// |---|---------|---------------|---|
/// | 1 | code    | [`ErrorCode`] | M |
/// | 2 | message | string        |   |
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Close {
    pub code: ErrorCode,
    pub message: Option<String>,
}

impl Wire for Close {
    const NAME: &'static str = "Close";

    fn encode_fields(&self, w: &mut Writer) {
        w.uint(1, true, self.code.to_wire());
        w.opt_str(2, false, self.message.as_deref());
    }

    fn decode_fields(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        let (mut code, mut message) = (None, None);
        while let Some(f) = r.next_field()? {
            match f.number {
                1 => code = Some(f.open_enum(true)?),
                2 => message = Some(f.string(false)?),
                _ => f.skip_unknown()?,
            }
        }
        Ok(Self {
            code: required(code, Self::NAME, 1)?,
            message,
        })
    }
}

// ---------------------------------------------------------------------------
// Calls
// ---------------------------------------------------------------------------

/// A call: a request the other end answers with a [`Reply`] of the same
/// `call_id`. The caller numbers its calls; an ID is not reused on a channel.
///
/// | # | Field   | Type         | M |
/// |---|---------|--------------|---|
/// | 1 | call_id | uint         | M |
/// | 2 | body    | [`CallBody`] | M |
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Call {
    pub call_id: u64,
    pub body: CallBody,
}

impl Wire for Call {
    const NAME: &'static str = "Call";

    fn encode_fields(&self, w: &mut Writer) {
        w.uint(1, true, self.call_id);
        w.message(2, true, &self.body);
    }

    fn decode_fields(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        let (mut call_id, mut body) = (None, None);
        while let Some(f) = r.next_field()? {
            match f.number {
                1 => call_id = Some(f.uint(true)?),
                2 => body = Some(f.message(true)?),
                _ => f.skip_unknown()?,
            }
        }
        Ok(Self {
            call_id: required(call_id, Self::NAME, 1)?,
            body: required(body, Self::NAME, 2)?,
        })
    }
}

/// What a call asks. An unknown variant is denied whatever its bit.
///
/// | # | Variant       | Type             | M |
/// |---|---------------|------------------|---|
/// | 1 | list_sessions | [`ListSessions`] | M |
/// | 2 | open_session  | [`OpenSession`]  | M |
/// | 3 | close_session | [`CloseSession`] | M |
/// | 4 | command       | [`Command`]      | M |
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CallBody {
    ListSessions(ListSessions),
    OpenSession(OpenSession),
    CloseSession(CloseSession),
    Command(Command),
}

impl Wire for CallBody {
    const NAME: &'static str = "CallBody";

    fn encode_fields(&self, w: &mut Writer) {
        match self {
            Self::ListSessions(v) => w.message(1, true, v),
            Self::OpenSession(v) => w.message(2, true, v),
            Self::CloseSession(v) => w.message(3, true, v),
            Self::Command(v) => w.message(4, true, v),
        }
    }

    fn decode_fields(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        one_variant(r, Self::NAME, |f| {
            Ok(match f.number {
                1 => Self::ListSessions(f.message(true)?),
                2 => Self::OpenSession(f.message(true)?),
                3 => Self::CloseSession(f.message(true)?),
                4 => Self::Command(f.message(true)?),
                _ => return Err(f.deny_unknown()),
            })
        })
    }
}

/// Lists the sessions the caller may see, a page at a time. Answered with a
/// [`SessionPage`].
///
/// | # | Field  | Type  | M |
/// |---|--------|-------|---|
/// | 1 | limit  | uint  | M |
/// | 2 | cursor | bytes | M |
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListSessions {
    /// The most sessions to return; the host may return fewer, and never
    /// more than [`MAX_PAGE_SESSIONS`].
    pub limit: u32,
    /// Where to continue: the previous page's `next_cursor`. Absent for the
    /// first page.
    pub cursor: Option<Vec<u8>>,
}

impl Wire for ListSessions {
    const NAME: &'static str = "ListSessions";

    fn encode_fields(&self, w: &mut Writer) {
        w.uint(1, true, u64::from(self.limit));
        w.opt_bytes(2, true, self.cursor.as_deref());
    }

    fn decode_fields(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        let (mut limit, mut cursor) = (None, None);
        while let Some(f) = r.next_field()? {
            match f.number {
                1 => limit = Some(f.u32(true)?),
                2 => cursor = Some(f.bytes(true, MAX_CURSOR_LEN)?),
                _ => f.skip_unknown()?,
            }
        }
        Ok(Self {
            limit: required(limit, Self::NAME, 1)?,
            cursor,
        })
    }
}

/// Opens a session: the host answers with [`Opened`], then sends the
/// session's events, first those after `resume_from` and then live ones,
/// until the caller closes it.
///
/// | # | Field       | Type         | M |
/// |---|-------------|--------------|---|
/// | 1 | session_id  | id           | M |
/// | 2 | resume_from | [`Position`] | M |
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenSession {
    pub session_id: String,
    /// The last position the caller holds. Absent: the caller holds nothing,
    /// and the events start from the beginning of the log.
    pub resume_from: Option<Position>,
}

impl Wire for OpenSession {
    const NAME: &'static str = "OpenSession";

    fn encode_fields(&self, w: &mut Writer) {
        w.str(1, true, &self.session_id);
        w.opt_message(2, true, self.resume_from.as_ref());
    }

    fn decode_fields(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        let (mut session_id, mut resume_from) = (None, None);
        while let Some(f) = r.next_field()? {
            match f.number {
                1 => session_id = Some(f.id(true)?),
                2 => resume_from = Some(f.message(true)?),
                _ => f.skip_unknown()?,
            }
        }
        Ok(Self {
            session_id: required(session_id, Self::NAME, 1)?,
            resume_from,
        })
    }
}

/// Stops the events of a session the caller opened. Answered with
/// [`ReplyBody::Closed`].
///
/// | # | Field      | Type | M |
/// |---|------------|------|---|
/// | 1 | session_id | id   | M |
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CloseSession {
    pub session_id: String,
}

impl Wire for CloseSession {
    const NAME: &'static str = "CloseSession";

    fn encode_fields(&self, w: &mut Writer) {
        w.str(1, true, &self.session_id);
    }

    fn decode_fields(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        let mut session_id = None;
        while let Some(f) = r.next_field()? {
            match f.number {
                1 => session_id = Some(f.id(true)?),
                _ => f.skip_unknown()?,
            }
        }
        Ok(Self {
            session_id: required(session_id, Self::NAME, 1)?,
        })
    }
}

/// A command to a session. A retry sends the same `command_id`, so the host
/// carries a command out at most once. Answered with a [`CommandResult`].
///
/// | # | Field         | Type          | M |
/// |---|---------------|---------------|---|
/// | 1 | command_id    | id            | M |
/// | 2 | session_id    | id            | M |
/// | 3 | expires_at_ms | uint          | M |
/// | 4 | owner_epoch   | uint          | M |
/// | 5 | op            | [`CommandOp`] | M |
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Command {
    /// Minted by the sender, kept across retries.
    pub command_id: String,
    pub session_id: String,
    /// When the command lapses, in Unix milliseconds. A retry keeps the
    /// first attempt's expiry.
    pub expires_at_ms: u64,
    /// The owner epoch the sender expects; a command naming another is
    /// refused. Absent: whichever is current, if the host allows that.
    pub owner_epoch: Option<u64>,
    pub op: CommandOp,
}

impl Wire for Command {
    const NAME: &'static str = "Command";

    fn encode_fields(&self, w: &mut Writer) {
        w.str(1, true, &self.command_id);
        w.str(2, true, &self.session_id);
        w.uint(3, true, self.expires_at_ms);
        w.opt_uint(4, true, self.owner_epoch);
        w.message(5, true, &self.op);
    }

    fn decode_fields(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        let (mut command_id, mut session_id, mut expires_at_ms, mut owner_epoch, mut op) =
            (None, None, None, None, None);
        while let Some(f) = r.next_field()? {
            match f.number {
                1 => command_id = Some(f.id(true)?),
                2 => session_id = Some(f.id(true)?),
                3 => expires_at_ms = Some(f.uint(true)?),
                4 => owner_epoch = Some(f.uint(true)?),
                5 => op = Some(f.message(true)?),
                _ => f.skip_unknown()?,
            }
        }
        Ok(Self {
            command_id: required(command_id, Self::NAME, 1)?,
            session_id: required(session_id, Self::NAME, 2)?,
            expires_at_ms: required(expires_at_ms, Self::NAME, 3)?,
            owner_epoch,
            op: required(op, Self::NAME, 5)?,
        })
    }
}

/// What a command does. An unknown variant is denied whatever its bit.
///
/// | # | Variant   | Type           | M |
/// |---|-----------|----------------|---|
/// | 1 | send      | [`SendText`]   | M |
/// | 2 | interrupt | empty          | M |
/// | 3 | stop      | empty          | M |
/// | 4 | answer    | [`Answer`]     | M |
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommandOp {
    /// A message for the agent: it starts a turn, or waits behind the one in
    /// flight.
    Send(SendText),
    /// Ends the turn in flight.
    Interrupt,
    /// Ends the turn in flight, drops the queued messages and stops the
    /// session.
    Stop,
    /// Answers an open prompt.
    Answer(Answer),
}

impl Wire for CommandOp {
    const NAME: &'static str = "CommandOp";

    fn encode_fields(&self, w: &mut Writer) {
        match self {
            Self::Send(v) => w.message(1, true, v),
            Self::Interrupt => w.empty(2, true),
            Self::Stop => w.empty(3, true),
            Self::Answer(v) => w.message(4, true, v),
        }
    }

    fn decode_fields(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        one_variant(r, Self::NAME, |f| {
            Ok(match f.number {
                1 => Self::Send(f.message(true)?),
                2 => {
                    f.empty(true)?;
                    Self::Interrupt
                }
                3 => {
                    f.empty(true)?;
                    Self::Stop
                }
                4 => Self::Answer(f.message(true)?),
                _ => return Err(f.deny_unknown()),
            })
        })
    }
}

/// The text of a [`CommandOp::Send`].
///
/// | # | Field | Type   | M |
/// |---|-------|--------|---|
/// | 1 | text  | string | M |
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SendText {
    pub text: String,
}

impl Wire for SendText {
    const NAME: &'static str = "SendText";

    fn encode_fields(&self, w: &mut Writer) {
        w.str(1, true, &self.text);
    }

    fn decode_fields(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        let mut text = None;
        while let Some(f) = r.next_field()? {
            match f.number {
                1 => text = Some(f.string(true)?),
                _ => f.skip_unknown()?,
            }
        }
        Ok(Self {
            text: required(text, Self::NAME, 1)?,
        })
    }
}

/// The answer to an open prompt. It applies only while `digest` is the
/// digest of the request the prompt shows.
///
/// | # | Field       | Type         | M |
/// |---|-------------|--------------|---|
/// | 1 | prompt_id   | id           | M |
/// | 2 | digest      | string       | M |
/// | 3 | decision    | [`Decision`] | M |
/// | 4 | message     | string       |   |
/// | 5 | always_tool | string       | M |
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answer {
    pub prompt_id: String,
    pub digest: String,
    pub decision: Decision,
    /// Words for the agent with a denial.
    pub message: Option<String>,
    /// With an approval: also approve this tool's later prompts without
    /// asking. Must-understand, since it widens what the answer allows.
    pub always_tool: Option<String>,
}

impl Wire for Answer {
    const NAME: &'static str = "Answer";

    fn encode_fields(&self, w: &mut Writer) {
        w.str(1, true, &self.prompt_id);
        w.str(2, true, &self.digest);
        w.uint(3, true, self.decision.to_wire());
        w.opt_str(4, false, self.message.as_deref());
        w.opt_str(5, true, self.always_tool.as_deref());
    }

    fn decode_fields(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        let (mut prompt_id, mut digest, mut decision, mut message, mut always_tool) =
            (None, None, None, None, None);
        while let Some(f) = r.next_field()? {
            match f.number {
                1 => prompt_id = Some(f.id(true)?),
                2 => digest = Some(f.string(true)?),
                3 => decision = Some(f.closed_enum(true)?),
                4 => message = Some(f.string(false)?),
                5 => always_tool = Some(f.string(true)?),
                _ => f.skip_unknown()?,
            }
        }
        Ok(Self {
            prompt_id: required(prompt_id, Self::NAME, 1)?,
            digest: required(digest, Self::NAME, 2)?,
            decision: required(decision, Self::NAME, 3)?,
            message,
            always_tool,
        })
    }
}

// ---------------------------------------------------------------------------
// Replies
// ---------------------------------------------------------------------------

/// The answer to a [`Call`].
///
/// | # | Field   | Type          | M |
/// |---|---------|---------------|---|
/// | 1 | call_id | uint          | M |
/// | 2 | body    | [`ReplyBody`] | M |
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reply {
    pub call_id: u64,
    pub body: ReplyBody,
}

impl Wire for Reply {
    const NAME: &'static str = "Reply";

    fn encode_fields(&self, w: &mut Writer) {
        w.uint(1, true, self.call_id);
        w.message(2, true, &self.body);
    }

    fn decode_fields(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        let (mut call_id, mut body) = (None, None);
        while let Some(f) = r.next_field()? {
            match f.number {
                1 => call_id = Some(f.uint(true)?),
                2 => body = Some(f.message(true)?),
                _ => f.skip_unknown()?,
            }
        }
        Ok(Self {
            call_id: required(call_id, Self::NAME, 1)?,
            body: required(body, Self::NAME, 2)?,
        })
    }
}

/// What a reply says. An unknown variant fails the call whatever its bit.
///
/// | # | Variant        | Type              | M |
/// |---|----------------|-------------------|---|
/// | 1 | error          | [`ErrorReply`]    | M |
/// | 2 | session_page   | [`SessionPage`]   | M |
/// | 3 | opened         | [`Opened`]        | M |
/// | 4 | closed         | empty             | M |
/// | 5 | command_result | [`CommandResult`] | M |
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReplyBody {
    Error(ErrorReply),
    SessionPage(SessionPage),
    Opened(Opened),
    Closed,
    CommandResult(CommandResult),
}

impl Wire for ReplyBody {
    const NAME: &'static str = "ReplyBody";

    fn encode_fields(&self, w: &mut Writer) {
        match self {
            Self::Error(v) => w.message(1, true, v),
            Self::SessionPage(v) => w.message(2, true, v),
            Self::Opened(v) => w.message(3, true, v),
            Self::Closed => w.empty(4, true),
            Self::CommandResult(v) => w.message(5, true, v),
        }
    }

    fn decode_fields(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        one_variant(r, Self::NAME, |f| {
            Ok(match f.number {
                1 => Self::Error(f.message(true)?),
                2 => Self::SessionPage(f.message(true)?),
                3 => Self::Opened(f.message(true)?),
                4 => {
                    f.empty(true)?;
                    Self::Closed
                }
                5 => Self::CommandResult(f.message(true)?),
                _ => return Err(f.deny_unknown()),
            })
        })
    }
}

/// A failed call.
///
/// | # | Field   | Type          | M |
/// |---|---------|---------------|---|
/// | 1 | code    | [`ErrorCode`] | M |
/// | 2 | message | string        |   |
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ErrorReply {
    pub code: ErrorCode,
    /// For people and logs. Never parsed.
    pub message: Option<String>,
}

impl Wire for ErrorReply {
    const NAME: &'static str = "ErrorReply";

    fn encode_fields(&self, w: &mut Writer) {
        w.uint(1, true, self.code.to_wire());
        w.opt_str(2, false, self.message.as_deref());
    }

    fn decode_fields(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        let (mut code, mut message) = (None, None);
        while let Some(f) = r.next_field()? {
            match f.number {
                1 => code = Some(f.open_enum(true)?),
                2 => message = Some(f.string(false)?),
                _ => f.skip_unknown()?,
            }
        }
        Ok(Self {
            code: required(code, Self::NAME, 1)?,
            message,
        })
    }
}

/// One page of sessions.
///
/// | # | Field       | Type                     | M |
/// |---|-------------|--------------------------|---|
/// | 1 | sessions    | list of [`SessionSummary`] | M |
/// | 2 | next_cursor | bytes                    | M |
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionPage {
    pub sessions: Vec<SessionSummary>,
    /// The cursor of the next page; absent on the last page.
    pub next_cursor: Option<Vec<u8>>,
}

impl Wire for SessionPage {
    const NAME: &'static str = "SessionPage";

    fn encode_fields(&self, w: &mut Writer) {
        w.list(1, true, &self.sessions);
        w.opt_bytes(2, true, self.next_cursor.as_deref());
    }

    fn decode_fields(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        let (mut sessions, mut next_cursor) = (None, None);
        while let Some(f) = r.next_field()? {
            match f.number {
                1 => sessions = Some(f.list(true, MAX_PAGE_SESSIONS)?),
                2 => next_cursor = Some(f.bytes(true, MAX_CURSOR_LEN)?),
                _ => f.skip_unknown()?,
            }
        }
        Ok(Self {
            sessions: required(sessions, Self::NAME, 1)?,
            next_cursor,
        })
    }
}

/// A session as a list shows it.
///
/// | # | Field         | Type             | M |
/// |---|---------------|------------------|---|
/// | 1 | session_id    | id               | M |
/// | 2 | state         | [`SessionState`] | M |
/// | 3 | access        | [`Access`]       | M |
/// | 4 | head          | [`Position`]     | M |
/// | 5 | title         | string           |   |
/// | 6 | agent         | string           |   |
/// | 7 | model         | string           |   |
/// | 8 | created_at_ms | uint             |   |
/// | 9 | updated_at_ms | uint             |   |
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionSummary {
    pub session_id: String,
    pub state: SessionState,
    /// What the caller may do in the session.
    pub access: Access,
    /// The position of the last event in the session's log.
    pub head: Position,
    pub title: Option<String>,
    /// The agent the session runs.
    pub agent: Option<String>,
    pub model: Option<String>,
    /// Unix milliseconds.
    pub created_at_ms: Option<u64>,
    /// Unix milliseconds.
    pub updated_at_ms: Option<u64>,
}

impl Wire for SessionSummary {
    const NAME: &'static str = "SessionSummary";

    fn encode_fields(&self, w: &mut Writer) {
        w.str(1, true, &self.session_id);
        w.uint(2, true, self.state.to_wire());
        w.uint(3, true, self.access.to_wire());
        w.message(4, true, &self.head);
        w.opt_str(5, false, self.title.as_deref());
        w.opt_str(6, false, self.agent.as_deref());
        w.opt_str(7, false, self.model.as_deref());
        w.opt_uint(8, false, self.created_at_ms);
        w.opt_uint(9, false, self.updated_at_ms);
    }

    fn decode_fields(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        let mut session_id = None;
        let mut state = None;
        let mut access = None;
        let mut head = None;
        let (mut title, mut agent, mut model) = (None, None, None);
        let (mut created_at_ms, mut updated_at_ms) = (None, None);
        while let Some(f) = r.next_field()? {
            match f.number {
                1 => session_id = Some(f.id(true)?),
                2 => state = Some(f.open_enum(true)?),
                3 => access = Some(f.open_enum(true)?),
                4 => head = Some(f.message(true)?),
                5 => title = Some(f.string(false)?),
                6 => agent = Some(f.string(false)?),
                7 => model = Some(f.string(false)?),
                8 => created_at_ms = Some(f.uint(false)?),
                9 => updated_at_ms = Some(f.uint(false)?),
                _ => f.skip_unknown()?,
            }
        }
        Ok(Self {
            session_id: required(session_id, Self::NAME, 1)?,
            state: required(state, Self::NAME, 2)?,
            access: required(access, Self::NAME, 3)?,
            head: required(head, Self::NAME, 4)?,
            title,
            agent,
            model,
            created_at_ms,
            updated_at_ms,
        })
    }
}

/// The answer to [`OpenSession`].
///
/// | # | Field           | Type             | M |
/// |---|-----------------|------------------|---|
/// | 1 | session_id      | id               | M |
/// | 2 | access          | [`Access`]       | M |
/// | 3 | state           | [`SessionState`] | M |
/// | 4 | head            | [`Position`]     | M |
/// | 5 | resumed         | bool             | M |
/// | 6 | turn_command_id | id               |   |
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Opened {
    pub session_id: String,
    pub access: Access,
    pub state: SessionState,
    /// The position of the last event in the log when the session opened.
    pub head: Position,
    /// True: the events that follow continue right after `resume_from`.
    /// False: the caller drops what it holds of the session and rebuilds it
    /// from the events that follow, which start at the beginning of the log.
    pub resumed: bool,
    /// The command that started the turn in flight, if one did.
    pub turn_command_id: Option<String>,
}

impl Wire for Opened {
    const NAME: &'static str = "Opened";

    fn encode_fields(&self, w: &mut Writer) {
        w.str(1, true, &self.session_id);
        w.uint(2, true, self.access.to_wire());
        w.uint(3, true, self.state.to_wire());
        w.message(4, true, &self.head);
        w.bool(5, true, self.resumed);
        w.opt_str(6, false, self.turn_command_id.as_deref());
    }

    fn decode_fields(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        let (mut session_id, mut access, mut state) = (None, None, None);
        let (mut head, mut resumed, mut turn_command_id) = (None, None, None);
        while let Some(f) = r.next_field()? {
            match f.number {
                1 => session_id = Some(f.id(true)?),
                2 => access = Some(f.open_enum(true)?),
                3 => state = Some(f.open_enum(true)?),
                4 => head = Some(f.message(true)?),
                5 => resumed = Some(f.bool(true)?),
                6 => turn_command_id = Some(f.id(false)?),
                _ => f.skip_unknown()?,
            }
        }
        Ok(Self {
            session_id: required(session_id, Self::NAME, 1)?,
            access: required(access, Self::NAME, 2)?,
            state: required(state, Self::NAME, 3)?,
            head: required(head, Self::NAME, 4)?,
            resumed: required(resumed, Self::NAME, 5)?,
            turn_command_id,
        })
    }
}

/// What became of a [`Command`].
///
/// | # | Field      | Type                 | M |
/// |---|------------|----------------------|---|
/// | 1 | command_id | id                   | M |
/// | 2 | outcome    | [`CommandOutcome`]   | M |
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandResult {
    pub command_id: String,
    pub outcome: CommandOutcome,
}

impl Wire for CommandResult {
    const NAME: &'static str = "CommandResult";

    fn encode_fields(&self, w: &mut Writer) {
        w.str(1, true, &self.command_id);
        w.message(2, true, &self.outcome);
    }

    fn decode_fields(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        let (mut command_id, mut outcome) = (None, None);
        while let Some(f) = r.next_field()? {
            match f.number {
                1 => command_id = Some(f.id(true)?),
                2 => outcome = Some(f.message(true)?),
                _ => f.skip_unknown()?,
            }
        }
        Ok(Self {
            command_id: required(command_id, Self::NAME, 1)?,
            outcome: required(outcome, Self::NAME, 2)?,
        })
    }
}

/// A command's outcome. An unknown variant fails the call whatever its bit.
///
/// | # | Variant   | Type           | M |
/// |---|-----------|----------------|---|
/// | 1 | accepted  | [`Accepted`]   | M |
/// | 2 | duplicate | [`Duplicate`]  | M |
/// | 3 | rejected  | [`Rejected`]   | M |
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommandOutcome {
    /// Recorded now.
    Accepted(Accepted),
    /// Recorded before, so not carried out again.
    Duplicate(Duplicate),
    /// Refused; nothing was recorded.
    Rejected(Rejected),
}

impl Wire for CommandOutcome {
    const NAME: &'static str = "CommandOutcome";

    fn encode_fields(&self, w: &mut Writer) {
        match self {
            Self::Accepted(v) => w.message(1, true, v),
            Self::Duplicate(v) => w.message(2, true, v),
            Self::Rejected(v) => w.message(3, true, v),
        }
    }

    fn decode_fields(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        one_variant(r, Self::NAME, |f| {
            Ok(match f.number {
                1 => Self::Accepted(f.message(true)?),
                2 => Self::Duplicate(f.message(true)?),
                3 => Self::Rejected(f.message(true)?),
                _ => return Err(f.deny_unknown()),
            })
        })
    }
}

/// A command recorded now.
///
/// | # | Field    | Type         | M |
/// |---|----------|--------------|---|
/// | 1 | position | [`Position`] | M |
/// | 2 | queued   | bool         | M |
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Accepted {
    /// Where the command's record sits in the log.
    pub position: Position,
    /// True for a message that waits behind the turn in flight.
    pub queued: bool,
}

impl Wire for Accepted {
    const NAME: &'static str = "Accepted";

    fn encode_fields(&self, w: &mut Writer) {
        w.message(1, true, &self.position);
        w.bool(2, true, self.queued);
    }

    fn decode_fields(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        let (mut position, mut queued) = (None, None);
        while let Some(f) = r.next_field()? {
            match f.number {
                1 => position = Some(f.message(true)?),
                2 => queued = Some(f.bool(true)?),
                _ => f.skip_unknown()?,
            }
        }
        Ok(Self {
            position: required(position, Self::NAME, 1)?,
            queued: required(queued, Self::NAME, 2)?,
        })
    }
}

/// A command recorded before.
///
/// | # | Field    | Type         | M |
/// |---|----------|--------------|---|
/// | 1 | position | [`Position`] | M |
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Duplicate {
    pub position: Position,
}

impl Wire for Duplicate {
    const NAME: &'static str = "Duplicate";

    fn encode_fields(&self, w: &mut Writer) {
        w.message(1, true, &self.position);
    }

    fn decode_fields(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        let mut position = None;
        while let Some(f) = r.next_field()? {
            match f.number {
                1 => position = Some(f.message(true)?),
                _ => f.skip_unknown()?,
            }
        }
        Ok(Self {
            position: required(position, Self::NAME, 1)?,
        })
    }
}

/// A refused command.
///
/// | # | Field  | Type             | M |
/// |---|--------|------------------|---|
/// | 1 | reason | [`RejectReason`] | M |
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rejected {
    pub reason: RejectReason,
}

impl Wire for Rejected {
    const NAME: &'static str = "Rejected";

    fn encode_fields(&self, w: &mut Writer) {
        w.uint(1, true, self.reason.to_wire());
    }

    fn decode_fields(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        let mut reason = None;
        while let Some(f) = r.next_field()? {
            match f.number {
                1 => reason = Some(f.open_enum(true)?),
                _ => f.skip_unknown()?,
            }
        }
        Ok(Self {
            reason: required(reason, Self::NAME, 1)?,
        })
    }
}

// ---------------------------------------------------------------------------
// Events
// ---------------------------------------------------------------------------

/// One event of an open session's log.
///
/// | # | Field      | Type           | M |
/// |---|------------|----------------|---|
/// | 1 | session_id | id             | M |
/// | 2 | position   | [`Position`]   | M |
/// | 3 | at_ms      | uint           | M |
/// | 4 | body       | [`EventBody`]  | M |
/// | 5 | chain_hash | bytes          |   |
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionEvent {
    pub session_id: String,
    pub position: Position,
    /// When the host recorded the event, in Unix milliseconds.
    pub at_ms: u64,
    pub body: EventBody,
    /// The hash that chains this event to the one before it in the host's
    /// log, sent when both ends have [`CapabilityFlags::CHAIN_HASH`].
    pub chain_hash: Option<Vec<u8>>,
}

impl Wire for SessionEvent {
    const NAME: &'static str = "SessionEvent";

    fn encode_fields(&self, w: &mut Writer) {
        w.str(1, true, &self.session_id);
        w.message(2, true, &self.position);
        w.uint(3, true, self.at_ms);
        w.message(4, true, &self.body);
        w.opt_bytes(5, false, self.chain_hash.as_deref());
    }

    fn decode_fields(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        let (mut session_id, mut position, mut at_ms) = (None, None, None);
        let (mut body, mut chain_hash) = (None, None);
        while let Some(f) = r.next_field()? {
            match f.number {
                1 => session_id = Some(f.id(true)?),
                2 => position = Some(f.message(true)?),
                3 => at_ms = Some(f.uint(true)?),
                4 => body = Some(f.message(true)?),
                5 => chain_hash = Some(f.bytes(false, MAX_CHAIN_HASH_LEN)?),
                _ => f.skip_unknown()?,
            }
        }
        Ok(Self {
            session_id: required(session_id, Self::NAME, 1)?,
            position: required(position, Self::NAME, 2)?,
            at_ms: required(at_ms, Self::NAME, 3)?,
            body: required(body, Self::NAME, 4)?,
            chain_hash,
        })
    }
}

/// What an event says. A variant this version doesn't know is skipped when
/// its bit is clear (the receiver still advances to its position) and denied
/// when set: the receiver stops applying that session's events and says a
/// newer version is needed.
///
/// | # | Variant          | Type                  | M |
/// |---|------------------|-----------------------|---|
/// | 1 | state            | [`StateChanged`]      | M |
/// | 2 | text             | [`TextChunk`]         |   |
/// | 3 | tool_call        | [`ToolCall`]          |   |
/// | 4 | tool_result      | [`ToolResult`]        |   |
/// | 5 | command_accepted | [`CommandAccepted`]   | M |
/// | 6 | prompt_opened    | [`PromptOpened`]      | M |
/// | 7 | prompt_resolved  | [`PromptResolved`]    | M |
/// | 8 | notice           | [`Notice`]            |   |
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EventBody {
    State(StateChanged),
    Text(TextChunk),
    ToolCall(ToolCall),
    ToolResult(ToolResult),
    CommandAccepted(CommandAccepted),
    PromptOpened(PromptOpened),
    PromptResolved(PromptResolved),
    Notice(Notice),
    /// A variant this version doesn't know, sent as safe to skip.
    Unknown(u32),
}

impl Wire for EventBody {
    const NAME: &'static str = "EventBody";

    fn encode_fields(&self, w: &mut Writer) {
        match self {
            Self::State(v) => w.message(1, true, v),
            Self::Text(v) => w.message(2, false, v),
            Self::ToolCall(v) => w.message(3, false, v),
            Self::ToolResult(v) => w.message(4, false, v),
            Self::CommandAccepted(v) => w.message(5, true, v),
            Self::PromptOpened(v) => w.message(6, true, v),
            Self::PromptResolved(v) => w.message(7, true, v),
            Self::Notice(v) => w.message(8, false, v),
            Self::Unknown(number) => w.empty(*number, false),
        }
    }

    fn decode_fields(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        one_variant(r, Self::NAME, |f| {
            Ok(match f.number {
                1 => Self::State(f.message(true)?),
                2 => Self::Text(f.message(false)?),
                3 => Self::ToolCall(f.message(false)?),
                4 => Self::ToolResult(f.message(false)?),
                5 => Self::CommandAccepted(f.message(true)?),
                6 => Self::PromptOpened(f.message(true)?),
                7 => Self::PromptResolved(f.message(true)?),
                8 => Self::Notice(f.message(false)?),
                number => {
                    f.skip_unknown()?;
                    Self::Unknown(number)
                }
            })
        })
    }
}

/// The session moved to another state.
///
/// | # | Field  | Type             | M |
/// |---|--------|------------------|---|
/// | 1 | state  | [`SessionState`] | M |
/// | 2 | stage  | [`FailStage`]    | M |
/// | 3 | reason | string           |   |
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StateChanged {
    pub state: SessionState,
    /// Where the turn failed, with [`SessionState::Failed`].
    pub stage: Option<FailStage>,
    /// Words for people about why.
    pub reason: Option<String>,
}

impl Wire for StateChanged {
    const NAME: &'static str = "StateChanged";

    fn encode_fields(&self, w: &mut Writer) {
        w.uint(1, true, self.state.to_wire());
        w.opt_uint(2, true, self.stage.map(|stage| stage.to_wire()));
        w.opt_str(3, false, self.reason.as_deref());
    }

    fn decode_fields(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        let (mut state, mut stage, mut reason) = (None, None, None);
        while let Some(f) = r.next_field()? {
            match f.number {
                1 => state = Some(f.open_enum(true)?),
                2 => stage = Some(f.open_enum(true)?),
                3 => reason = Some(f.string(false)?),
                _ => f.skip_unknown()?,
            }
        }
        Ok(Self {
            state: required(state, Self::NAME, 1)?,
            stage,
            reason,
        })
    }
}

/// A piece of streamed text.
///
/// | # | Field  | Type           | M |
/// |---|--------|----------------|---|
/// | 1 | stream | [`TextStream`] | M |
/// | 2 | text   | string         | M |
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextChunk {
    pub stream: TextStream,
    pub text: String,
}

impl Wire for TextChunk {
    const NAME: &'static str = "TextChunk";

    fn encode_fields(&self, w: &mut Writer) {
        w.uint(1, true, self.stream.to_wire());
        w.str(2, true, &self.text);
    }

    fn decode_fields(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        let (mut stream, mut text) = (None, None);
        while let Some(f) = r.next_field()? {
            match f.number {
                1 => stream = Some(f.open_enum(true)?),
                2 => text = Some(f.string(true)?),
                _ => f.skip_unknown()?,
            }
        }
        Ok(Self {
            stream: required(stream, Self::NAME, 1)?,
            text: required(text, Self::NAME, 2)?,
        })
    }
}

/// The agent called a tool.
///
/// | # | Field        | Type   | M |
/// |---|--------------|--------|---|
/// | 1 | tool_call_id | id     | M |
/// | 2 | name         | string | M |
/// | 3 | input_json   | string |   |
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolCall {
    pub tool_call_id: String,
    pub name: String,
    /// The tool's input as JSON text, for display.
    pub input_json: Option<String>,
}

impl Wire for ToolCall {
    const NAME: &'static str = "ToolCall";

    fn encode_fields(&self, w: &mut Writer) {
        w.str(1, true, &self.tool_call_id);
        w.str(2, true, &self.name);
        w.opt_str(3, false, self.input_json.as_deref());
    }

    fn decode_fields(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        let (mut tool_call_id, mut name, mut input_json) = (None, None, None);
        while let Some(f) = r.next_field()? {
            match f.number {
                1 => tool_call_id = Some(f.id(true)?),
                2 => name = Some(f.string(true)?),
                3 => input_json = Some(f.string(false)?),
                _ => f.skip_unknown()?,
            }
        }
        Ok(Self {
            tool_call_id: required(tool_call_id, Self::NAME, 1)?,
            name: required(name, Self::NAME, 2)?,
            input_json,
        })
    }
}

/// A tool call finished.
///
/// | # | Field        | Type   | M |
/// |---|--------------|--------|---|
/// | 1 | tool_call_id | id     | M |
/// | 2 | is_error     | bool   | M |
/// | 3 | output       | string |   |
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolResult {
    pub tool_call_id: String,
    pub is_error: bool,
    /// The tool's output, for display.
    pub output: Option<String>,
}

impl Wire for ToolResult {
    const NAME: &'static str = "ToolResult";

    fn encode_fields(&self, w: &mut Writer) {
        w.str(1, true, &self.tool_call_id);
        w.bool(2, true, self.is_error);
        w.opt_str(3, false, self.output.as_deref());
    }

    fn decode_fields(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        let (mut tool_call_id, mut is_error, mut output) = (None, None, None);
        while let Some(f) = r.next_field()? {
            match f.number {
                1 => tool_call_id = Some(f.id(true)?),
                2 => is_error = Some(f.bool(true)?),
                3 => output = Some(f.string(false)?),
                _ => f.skip_unknown()?,
            }
        }
        Ok(Self {
            tool_call_id: required(tool_call_id, Self::NAME, 1)?,
            is_error: required(is_error, Self::NAME, 2)?,
            output,
        })
    }
}

/// A command was recorded, so everyone watching sees it.
///
/// | # | Field      | Type            | M |
/// |---|------------|-----------------|---|
/// | 1 | command_id | id              | M |
/// | 2 | kind       | [`CommandKind`] | M |
/// | 3 | queued     | bool            | M |
/// | 4 | text       | string          |   |
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandAccepted {
    pub command_id: String,
    pub kind: CommandKind,
    /// True for a message that waits behind the turn in flight.
    pub queued: bool,
    /// The text of a [`CommandKind::Send`].
    pub text: Option<String>,
}

impl Wire for CommandAccepted {
    const NAME: &'static str = "CommandAccepted";

    fn encode_fields(&self, w: &mut Writer) {
        w.str(1, true, &self.command_id);
        w.uint(2, true, self.kind.to_wire());
        w.bool(3, true, self.queued);
        w.opt_str(4, false, self.text.as_deref());
    }

    fn decode_fields(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        let (mut command_id, mut kind, mut queued, mut text) = (None, None, None, None);
        while let Some(f) = r.next_field()? {
            match f.number {
                1 => command_id = Some(f.id(true)?),
                2 => kind = Some(f.open_enum(true)?),
                3 => queued = Some(f.bool(true)?),
                4 => text = Some(f.string(false)?),
                _ => f.skip_unknown()?,
            }
        }
        Ok(Self {
            command_id: required(command_id, Self::NAME, 1)?,
            kind: required(kind, Self::NAME, 2)?,
            queued: required(queued, Self::NAME, 3)?,
            text,
        })
    }
}

/// The agent asks for approval. An [`Answer`] names `prompt_id` and
/// `digest`.
///
/// | # | Field         | Type   | M |
/// |---|---------------|--------|---|
/// | 1 | prompt_id     | id     | M |
/// | 2 | digest        | string | M |
/// | 3 | tool_name     | string | M |
/// | 4 | title         | string |   |
/// | 5 | detail_json   | string |   |
/// | 6 | expires_at_ms | uint   |   |
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PromptOpened {
    pub prompt_id: String,
    /// The digest of the request the prompt shows.
    pub digest: String,
    /// The tool the agent wants to use; absent when the request names none.
    pub tool_name: Option<String>,
    pub title: Option<String>,
    /// What the prompt shows, as JSON text.
    pub detail_json: Option<String>,
    /// When the prompt stops waiting, in Unix milliseconds.
    pub expires_at_ms: Option<u64>,
}

impl Wire for PromptOpened {
    const NAME: &'static str = "PromptOpened";

    fn encode_fields(&self, w: &mut Writer) {
        w.str(1, true, &self.prompt_id);
        w.str(2, true, &self.digest);
        w.opt_str(3, true, self.tool_name.as_deref());
        w.opt_str(4, false, self.title.as_deref());
        w.opt_str(5, false, self.detail_json.as_deref());
        w.opt_uint(6, false, self.expires_at_ms);
    }

    fn decode_fields(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        let (mut prompt_id, mut digest, mut tool_name) = (None, None, None);
        let (mut title, mut detail_json, mut expires_at_ms) = (None, None, None);
        while let Some(f) = r.next_field()? {
            match f.number {
                1 => prompt_id = Some(f.id(true)?),
                2 => digest = Some(f.string(true)?),
                3 => tool_name = Some(f.string(true)?),
                4 => title = Some(f.string(false)?),
                5 => detail_json = Some(f.string(false)?),
                6 => expires_at_ms = Some(f.uint(false)?),
                _ => f.skip_unknown()?,
            }
        }
        Ok(Self {
            prompt_id: required(prompt_id, Self::NAME, 1)?,
            digest: required(digest, Self::NAME, 2)?,
            tool_name,
            title,
            detail_json,
            expires_at_ms,
        })
    }
}

/// A prompt closed: answered, by anyone, or cancelled.
///
/// | # | Field     | Type | M |
/// |---|-----------|------|---|
/// | 1 | prompt_id | id   | M |
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PromptResolved {
    pub prompt_id: String,
}

impl Wire for PromptResolved {
    const NAME: &'static str = "PromptResolved";

    fn encode_fields(&self, w: &mut Writer) {
        w.str(1, true, &self.prompt_id);
    }

    fn decode_fields(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        let mut prompt_id = None;
        while let Some(f) = r.next_field()? {
            match f.number {
                1 => prompt_id = Some(f.id(true)?),
                _ => f.skip_unknown()?,
            }
        }
        Ok(Self {
            prompt_id: required(prompt_id, Self::NAME, 1)?,
        })
    }
}

/// Words from the host or the agent for the people watching.
///
/// | # | Field | Type            | M |
/// |---|-------|-----------------|---|
/// | 1 | level | [`NoticeLevel`] | M |
/// | 2 | text  | string          | M |
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub level: NoticeLevel,
    pub text: String,
}

impl Wire for Notice {
    const NAME: &'static str = "Notice";

    fn encode_fields(&self, w: &mut Writer) {
        w.uint(1, true, self.level.to_wire());
        w.str(2, true, &self.text);
    }

    fn decode_fields(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        let (mut level, mut text) = (None, None);
        while let Some(f) = r.next_field()? {
            match f.number {
                1 => level = Some(f.open_enum(true)?),
                2 => text = Some(f.string(true)?),
                _ => f.skip_unknown()?,
            }
        }
        Ok(Self {
            level: required(level, Self::NAME, 1)?,
            text: required(text, Self::NAME, 2)?,
        })
    }
}

/// What can still be read of a message that failed to decode: which
/// top-level variant it is, and the call ID of a call or reply or the session
/// ID of an event. Used to deny a message precisely instead of closing the
/// channel.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Peek {
    pub variant: Option<u32>,
    pub call_id: Option<u64>,
    pub session_id: Option<String>,
}

pub(crate) fn peek(bytes: &[u8]) -> Peek {
    let mut out = Peek::default();
    let mut top = crate::codec::reader("Message", bytes);
    let Ok(Some(variant)) = top.next_field() else {
        return out;
    };
    out.variant = Some(variant.number);
    let mut inner = crate::codec::reader("Message", variant.raw());
    let Ok(Some(first)) = inner.next_field() else {
        return out;
    };
    if first.number != 1 {
        return out;
    }
    match variant.number {
        2 | 3 => out.call_id = first.uint(true).ok(),
        4 => out.session_id = first.id(true).ok(),
        _ => {}
    }
    out
}
