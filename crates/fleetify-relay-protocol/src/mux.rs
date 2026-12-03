//! Fragmentation, multiplexing and padding inside the encryption.
//!
//! Everything here travels in the data of sealed records, so the relay sees
//! none of it. A record's data is a length, the *content*, and zero padding:
//!
//! ```text
//! data    = u16be(len(content)) || content || zero bytes up to a size bucket
//! content = frame*
//! ```
//!
//! The content is a run of frames. Most are *fragments* of messages: schema
//! messages (up to [`MAX_MESSAGE_LEN`] bytes) are cut into pieces that fit a
//! record and put back together at the other end. Every message travels on
//! a *stream*. Within a stream, messages arrive whole and in order; between
//! streams there is no order, which is what lets a prompt or a stop overtake
//! a large transfer.
//!
//! - **Streams.** Each end opens its own streams, numbered from 1 in the
//!   order it opens them; stream 0, the *control stream*, is open from the
//!   start in both directions and carries each end's first message, its
//!   capabilities, before anything else.
//! - **Credit.** The receiving end grants each stream a window of
//!   [`STREAM_WINDOW`] bytes and gives credit back as its caller takes the
//!   messages. A stream whose credit ran out waits; the others don't.
//! - **Priority.** Each stream has a [`Class`]. When a record is built, the
//!   highest class with something it may send goes first, and streams of one
//!   class take turns.
//! - **Resets.** Nothing is dropped without the other end knowing: an end
//!   that abandons its own stream sends `RESET_STREAM`, an end that refuses
//!   the other's stream sends `STOP_STREAM`, and an end that breaks a rule
//!   fails the channel.
//!
//! [`Mux`] does no I/O and keeps no clock: the caller (usually
//! [`crate::endpoint::Endpoint`]) asks it to build record content on its tick
//! and hands it the content of records that arrived. `docs/RELAY_PROTOCOL.md`
//! section 9 gives every byte.

use std::collections::{BTreeMap, VecDeque};

use crate::channel::MAX_RECORD_DATA;
use crate::codec::MAX_MESSAGE_LEN;
use crate::link::TraceId;
use crate::schema::{CallBody, CommandOp, EventBody, Message, ReplyBody};

/// The type byte of a fragment of a message.
pub const FRAME_STREAM: u8 = 0x01;

/// The type byte of a credit grant.
pub const FRAME_CREDIT: u8 = 0x02;

/// The type byte of a sender abandoning its own stream.
pub const FRAME_RESET_STREAM: u8 = 0x03;

/// The type byte of a receiver refusing the other end's stream.
pub const FRAME_STOP_STREAM: u8 = 0x04;

/// The type byte of the last frame an end sends on a channel it leaves for a
/// new one.
pub const FRAME_SWITCH: u8 = 0x05;

/// Fragment flag: the first fragment ever sent on the stream; a class byte
/// follows the stream ID.
pub const FLAG_OPEN: u8 = 0x01;

/// Fragment flag: the first fragment of a message; the message's length
/// follows.
pub const FLAG_START: u8 = 0x02;

/// Fragment flag: the stream ends after the message this fragment completes
/// (or, on an empty fragment, at once).
pub const FLAG_FIN: u8 = 0x04;

/// The fixed part of a fragment's header: type, flags, stream ID, length.
pub const FRAGMENT_HEADER_LEN: usize = 1 + 1 + 4 + 2;

/// The length of a credit frame.
pub const CREDIT_FRAME_LEN: usize = 1 + 4 + 4;

/// The length of a `RESET_STREAM` or `STOP_STREAM` frame.
pub const STREAM_END_FRAME_LEN: usize = 1 + 4 + 1;

/// The length of a switch frame: its type and a handshake hash.
pub const SWITCH_FRAME_LEN: usize = 1 + 32;

/// The length prefix at the start of record data.
pub const CONTENT_LEN_PREFIX: usize = 2;

/// The most content one record holds.
pub const MAX_CONTENT_LEN: usize = MAX_RECORD_DATA - CONTENT_LEN_PREFIX;

/// The credit window of every stream, in bytes of message.
pub const STREAM_WINDOW: u32 = 256 * 1024;

/// The most streams one end has live at once, the control stream included.
pub const MAX_STREAMS: usize = 32;

/// The most of one message a fragment carries before the next stream of the
/// same class gets a turn.
pub const FRAGMENT_QUANTUM: usize = 16 * 1024;

/// A stream, numbered by the end that sends on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct StreamId(pub u32);

impl StreamId {
    /// The control stream, open from the start in both directions.
    pub const CONTROL: Self = Self(0);
}

/// A stream's priority class. Lower goes first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Class {
    /// The control stream only: capabilities and close.
    Control,
    /// What a person is waiting on: stop, interrupt, answers to prompts,
    /// prompts opening and closing, state changes, command outcomes.
    Urgent,
    /// Calls and replies of ordinary size: listing, opening, messages.
    Interactive,
    /// Streamed output and large pages.
    Bulk,
}

impl Class {
    /// Every class, highest first.
    pub const ALL: [Self; 4] = [Self::Control, Self::Urgent, Self::Interactive, Self::Bulk];

    /// The class's byte.
    pub fn to_byte(self) -> u8 {
        self as u8
    }

    /// The class a byte names, if this version defines it.
    pub fn from_byte(byte: u8) -> Option<Self> {
        Self::ALL.get(usize::from(byte)).copied()
    }

    pub(crate) fn index(self) -> usize {
        self as usize
    }

    /// The class a schema message travels in.
    ///
    /// Events of one session can land in different classes, so a prompt
    /// overtakes the text before it. A receiver that needs the session's
    /// order uses the events' positions.
    pub fn of(message: &Message) -> Self {
        match message {
            Message::Capabilities(_) | Message::Close(_) => Self::Control,
            Message::Call(call) => match &call.body {
                CallBody::Command(command) => match command.op {
                    CommandOp::Send(_) => Self::Interactive,
                    _ => Self::Urgent,
                },
                _ => Self::Interactive,
            },
            Message::Reply(reply) => match reply.body {
                ReplyBody::SessionPage(_) => Self::Bulk,
                ReplyBody::CommandResult(_) => Self::Urgent,
                _ => Self::Interactive,
            },
            Message::Event(event) => match event.body {
                EventBody::State(_)
                | EventBody::CommandAccepted(_)
                | EventBody::PromptOpened(_)
                | EventBody::PromptResolved(_) => Self::Urgent,
                EventBody::Notice(_) => Self::Interactive,
                _ => Self::Bulk,
            },
            Message::Unknown(_) => Self::Interactive,
        }
    }
}

/// Why the multiplexer refused a call, or failed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum MuxError {
    #[error("stream {0} isn't open for sending")]
    NotSending(u32),
    #[error("stream {0} isn't open for receiving")]
    NotReceiving(u32),
    #[error("the control stream can't be ended, reset or stopped")]
    ControlStream,
    #[error("the control class belongs to the control stream")]
    ControlClass,
    #[error("{MAX_STREAMS} streams are live already")]
    TooManyStreams,
    #[error("every stream ID has been used")]
    StreamIdsExhausted,
    #[error("a message must be 1 to {max} bytes, not {len}")]
    MessageSize { len: usize, max: usize },
    #[error("stream {stream} has too much queued; send again once it drains")]
    QueueFull { stream: u32 },
    #[error("padding buckets: {0}")]
    Padding(&'static str),
    /// The other end broke a rule. The multiplexer, and with it the
    /// channel, is failed.
    #[error("the other end broke the multiplexing rules: {0}")]
    Violation(&'static str),
    #[error("the multiplexer failed earlier and can't be used")]
    Failed,
}

/// The sizes record data is padded to, so a record's size says little about
/// what it carries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Padding {
    buckets: Vec<usize>,
}

impl Padding {
    /// The buckets used by default, in bytes of record data.
    pub const DEFAULT_BUCKETS: [usize; 5] = [256, 1024, 4096, 16_384, MAX_RECORD_DATA];

    /// Padding to `sizes`, strictly ascending, each from 2 to
    /// [`MAX_RECORD_DATA`] bytes. The largest record size is added when it
    /// is missing, so every record has a bucket.
    pub fn buckets(sizes: &[usize]) -> Result<Self, MuxError> {
        if sizes.windows(2).any(|pair| pair[0] >= pair[1]) {
            return Err(MuxError::Padding("the sizes must be strictly ascending"));
        }
        if sizes
            .iter()
            .any(|&size| !(CONTENT_LEN_PREFIX..=MAX_RECORD_DATA).contains(&size))
        {
            return Err(MuxError::Padding("each size must be 2 to 65,518 bytes"));
        }
        let mut buckets = sizes.to_vec();
        if buckets.last() != Some(&MAX_RECORD_DATA) {
            buckets.push(MAX_RECORD_DATA);
        }
        Ok(Self { buckets })
    }

    /// No padding: each record is as long as its content needs.
    pub fn none() -> Self {
        Self {
            buckets: Vec::new(),
        }
    }

    /// The record data length for `content_len` bytes of content.
    pub fn data_len(&self, content_len: usize) -> usize {
        let needed = CONTENT_LEN_PREFIX + content_len;
        self.buckets
            .iter()
            .copied()
            .find(|&bucket| bucket >= needed)
            .unwrap_or(needed)
    }

    /// The record data for `content` (at most [`MAX_CONTENT_LEN`] bytes):
    /// its length, the content, then zeros up to the bucket.
    pub fn pad(&self, content: &[u8]) -> Vec<u8> {
        debug_assert!(content.len() <= MAX_CONTENT_LEN);
        let mut data = Vec::with_capacity(self.data_len(content.len()));
        // MAX_CONTENT_LEN fits 16 bits.
        data.extend_from_slice(&(content.len() as u16).to_be_bytes());
        data.extend_from_slice(content);
        data.resize(self.data_len(content.len()), 0);
        data
    }
}

impl Default for Padding {
    fn default() -> Self {
        Self {
            buckets: Self::DEFAULT_BUCKETS.to_vec(),
        }
    }
}

/// The content of record `data`: checks the length prefix and that every
/// padding byte is zero. Any length of padding is accepted.
pub fn unpad(data: &[u8]) -> Result<&[u8], MuxError> {
    let Some((prefix, rest)) = data.split_first_chunk::<CONTENT_LEN_PREFIX>() else {
        return Err(MuxError::Violation("record data shorter than its length"));
    };
    let len = usize::from(u16::from_be_bytes(*prefix));
    if len > rest.len() {
        return Err(MuxError::Violation("content longer than its record"));
    }
    let (content, padding) = rest.split_at(len);
    if padding.iter().any(|&byte| byte != 0) {
        return Err(MuxError::Violation("padding that isn't zero"));
    }
    Ok(content)
}

/// The multiplexer's limits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MuxConfig {
    /// The most bytes queued on one stream, sent or not yet sent. A stream
    /// with nothing queued takes one message of any allowed size.
    pub max_queued_bytes: usize,
}

impl Default for MuxConfig {
    fn default() -> Self {
        Self {
            max_queued_bytes: 2 * MAX_MESSAGE_LEN,
        }
    }
}

/// Record content built by [`Mux::build`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Built {
    pub content: Vec<u8>,
    /// The trace ID of the first traced message that starts in this
    /// content, for the link frame that carries the record.
    pub trace: Option<TraceId>,
    /// Whether the content ends with the switch frame asked for. It is held
    /// back until this end's first control message has gone out whole.
    pub switched: bool,
}

/// What happened on a stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MuxEvent {
    /// A whole message from the other end.
    Message {
        stream: StreamId,
        class: Class,
        message: Vec<u8>,
    },
    /// The other end ended its stream; every message on it was delivered.
    Finished { stream: StreamId },
    /// The other end abandoned its stream: its messages not yet delivered
    /// are gone.
    Reset { stream: StreamId, reason: u8 },
    /// The other end refused this end's stream: the messages still queued
    /// on it are gone.
    Stopped { stream: StreamId, reason: u8 },
}

#[derive(Debug)]
struct OutMessage {
    bytes: Vec<u8>,
    trace: Option<TraceId>,
}

/// A stream this end sends on.
#[derive(Debug)]
struct SendStream {
    class: Class,
    /// Whether the other end knows the stream (its first fragment went).
    announced: bool,
    queue: VecDeque<OutMessage>,
    queued_bytes: usize,
    /// How much of the front message went, while it is in progress.
    sent: Option<usize>,
    /// The window less what was started and not yet given back. Negative
    /// after a message larger than the window.
    credit: i64,
    fin_requested: bool,
    /// FIN or RESET_STREAM sent. The stream stays live until its credit is
    /// all back.
    ended: bool,
}

impl SendStream {
    fn new(class: Class, announced: bool) -> Self {
        Self {
            class,
            announced,
            queue: VecDeque::new(),
            queued_bytes: 0,
            sent: None,
            credit: i64::from(STREAM_WINDOW),
            fin_requested: false,
            ended: false,
        }
    }

    /// The fewest bytes the stream's next frame takes, if it may send.
    fn next_frame_min(&self) -> Option<usize> {
        if self.ended {
            return None;
        }
        let open = usize::from(!self.announced);
        match (self.sent, self.queue.front()) {
            (Some(_), Some(_)) => Some(FRAGMENT_HEADER_LEN + open + 1),
            (None, Some(message)) => {
                let len = message.bytes.len() as i64;
                let window = i64::from(STREAM_WINDOW);
                // A message starts when it fits the credit, or when nothing is
                // outstanding: a message larger than the window goes alone.
                (self.credit >= len || self.credit >= window)
                    .then_some(FRAGMENT_HEADER_LEN + open + 4 + 1)
            }
            (_, None) if self.fin_requested => Some(FRAGMENT_HEADER_LEN + open),
            _ => None,
        }
    }
}

#[derive(Debug)]
struct Partial {
    len: usize,
    received: usize,
    /// Empty on a stopped stream, whose bytes are counted and dropped.
    buf: Vec<u8>,
}

/// A stream the other end sends on.
#[derive(Debug)]
struct RecvStream {
    class: Class,
    partial: Option<Partial>,
    ready: VecDeque<Vec<u8>>,
    /// Bytes of messages started and not yet given back as credit.
    unreturned: u64,
    /// Bytes the caller took and that wait to be given back.
    taken: u64,
    /// FIN or RESET_STREAM received.
    ended: bool,
    /// This end sent STOP_STREAM: what arrives is counted, given back and
    /// dropped until the other end ends the stream.
    stopped: bool,
}

impl RecvStream {
    fn new(class: Class) -> Self {
        Self {
            class,
            partial: None,
            ready: VecDeque::new(),
            unreturned: 0,
            taken: 0,
            ended: false,
            stopped: false,
        }
    }

    fn is_drained(&self) -> bool {
        self.ready.is_empty() && self.partial.is_none()
    }
}

#[derive(Debug, Clone, Copy)]
enum ControlFrame {
    Credit { stream: u32, increment: u32 },
    ResetStream { stream: u32, reason: u8 },
    StopStream { stream: u32, reason: u8 },
}

impl ControlFrame {
    fn len(&self) -> usize {
        match self {
            Self::Credit { .. } => CREDIT_FRAME_LEN,
            Self::ResetStream { .. } | Self::StopStream { .. } => STREAM_END_FRAME_LEN,
        }
    }

    fn encode(&self, out: &mut Vec<u8>) {
        match *self {
            Self::Credit { stream, increment } => {
                out.push(FRAME_CREDIT);
                out.extend_from_slice(&stream.to_be_bytes());
                out.extend_from_slice(&increment.to_be_bytes());
            }
            Self::ResetStream { stream, reason } => {
                out.push(FRAME_RESET_STREAM);
                out.extend_from_slice(&stream.to_be_bytes());
                out.push(reason);
            }
            Self::StopStream { stream, reason } => {
                out.push(FRAME_STOP_STREAM);
                out.extend_from_slice(&stream.to_be_bytes());
                out.push(reason);
            }
        }
    }
}

#[derive(Debug, Clone, Copy)]
enum ReadyEntry {
    Message(u32),
    End(u32),
}

/// The streams of one conversation, at one end.
#[derive(Debug)]
pub struct Mux {
    config: MuxConfig,
    send: BTreeMap<u32, SendStream>,
    recv: BTreeMap<u32, RecvStream>,
    next_local: u32,
    highest_remote: u32,
    /// This end's streams per class, in turn order.
    rotation: [VecDeque<u32>; 4],
    control: VecDeque<ControlFrame>,
    /// This end's first control message has gone out whole.
    first_sent: bool,
    /// The other end's first control message arrived whole.
    peer_ready: bool,
    /// Messages and stream ends ready for the caller, per class, in the
    /// order they completed.
    ready: [VecDeque<ReadyEntry>; 4],
    notices: VecDeque<MuxEvent>,
    failed: bool,
}

impl Mux {
    /// A multiplexer whose first message, on the control stream, is
    /// `first_control_message`: the end's capabilities. Nothing else goes out
    /// before it, and nothing but it is accepted first from the other end.
    pub fn new(first_control_message: Vec<u8>, config: MuxConfig) -> Result<Self, MuxError> {
        check_message_len(first_control_message.len())?;
        let mut control = SendStream::new(Class::Control, true);
        control.queued_bytes = first_control_message.len();
        control.queue.push_back(OutMessage {
            bytes: first_control_message,
            trace: None,
        });
        let mut send = BTreeMap::new();
        send.insert(0, control);
        let mut recv = BTreeMap::new();
        recv.insert(0, RecvStream::new(Class::Control));
        let mut rotation: [VecDeque<u32>; 4] = Default::default();
        rotation[Class::Control.index()].push_back(0);
        Ok(Self {
            config,
            send,
            recv,
            next_local: 1,
            highest_remote: 0,
            rotation,
            control: VecDeque::new(),
            first_sent: false,
            peer_ready: false,
            ready: Default::default(),
            notices: VecDeque::new(),
            failed: false,
        })
    }

    /// Whether the other end's first control message has arrived.
    pub fn is_peer_ready(&self) -> bool {
        self.peer_ready
    }

    /// Whether the multiplexer failed.
    pub fn is_failed(&self) -> bool {
        self.failed
    }

    /// Whether [`Mux::build`] has anything to put in a record now.
    pub fn has_pending(&self) -> bool {
        (self.first_sent && !self.control.is_empty())
            || self
                .send
                .iter()
                .any(|(&id, s)| (self.first_sent || id == 0) && s.next_frame_min().is_some())
    }

    /// Bytes queued on this end's `stream`, sent or not.
    pub fn queued_bytes(&self, stream: StreamId) -> Option<usize> {
        self.send.get(&stream.0).map(|s| s.queued_bytes)
    }

    /// Opens a stream of `class` for sending. Nothing goes on the wire until
    /// its first message does.
    pub fn open(&mut self, class: Class) -> Result<StreamId, MuxError> {
        self.check_failed()?;
        if class == Class::Control {
            return Err(MuxError::ControlClass);
        }
        if self.send.len() >= MAX_STREAMS {
            return Err(MuxError::TooManyStreams);
        }
        let id = self.next_local;
        self.next_local = id.checked_add(1).ok_or(MuxError::StreamIdsExhausted)?;
        self.send.insert(id, SendStream::new(class, false));
        self.rotation[class.index()].push_back(id);
        Ok(StreamId(id))
    }

    /// Queues `message` on `stream`, with the trace ID that follows it.
    pub fn send(
        &mut self,
        stream: StreamId,
        message: Vec<u8>,
        trace: Option<TraceId>,
    ) -> Result<(), MuxError> {
        self.check_failed()?;
        check_message_len(message.len())?;
        let max_queued = self.config.max_queued_bytes;
        let s = self
            .send
            .get_mut(&stream.0)
            .filter(|s| !s.ended && !s.fin_requested)
            .ok_or(MuxError::NotSending(stream.0))?;
        if !s.queue.is_empty() && s.queued_bytes + message.len() > max_queued {
            return Err(MuxError::QueueFull { stream: stream.0 });
        }
        s.queued_bytes += message.len();
        s.queue.push_back(OutMessage {
            bytes: message,
            trace,
        });
        Ok(())
    }

    /// Ends this end's `stream` once its queued messages have gone.
    pub fn finish(&mut self, stream: StreamId) -> Result<(), MuxError> {
        self.check_failed()?;
        if stream == StreamId::CONTROL {
            return Err(MuxError::ControlStream);
        }
        let s = self
            .send
            .get_mut(&stream.0)
            .filter(|s| !s.ended && !s.fin_requested)
            .ok_or(MuxError::NotSending(stream.0))?;
        if !s.announced && s.queue.is_empty() {
            // The other end never heard of it.
            self.retire_send(stream.0);
        } else {
            s.fin_requested = true;
        }
        Ok(())
    }

    /// Abandons this end's `stream` at once: what is queued is dropped, and
    /// the other end is told with `RESET_STREAM`.
    pub fn reset(&mut self, stream: StreamId, reason: u8) -> Result<(), MuxError> {
        self.check_failed()?;
        if stream == StreamId::CONTROL {
            return Err(MuxError::ControlStream);
        }
        let s = self
            .send
            .get_mut(&stream.0)
            .filter(|s| !s.ended)
            .ok_or(MuxError::NotSending(stream.0))?;
        s.queue.clear();
        s.queued_bytes = 0;
        s.sent = None;
        s.fin_requested = false;
        s.ended = true;
        if s.announced {
            self.control.push_back(ControlFrame::ResetStream {
                stream: stream.0,
                reason,
            });
        } else {
            // Nothing of it went out, so no credit is owed.
            s.credit = i64::from(STREAM_WINDOW);
        }
        self.maybe_retire_send(stream.0);
        Ok(())
    }

    /// Refuses the other end's `stream`: what it holds is dropped, and the
    /// other end is told with `STOP_STREAM`.
    pub fn stop(&mut self, stream: StreamId, reason: u8) -> Result<(), MuxError> {
        self.check_failed()?;
        if stream == StreamId::CONTROL {
            return Err(MuxError::ControlStream);
        }
        let s = self
            .recv
            .get_mut(&stream.0)
            .filter(|s| !s.stopped)
            .ok_or(MuxError::NotReceiving(stream.0))?;
        s.ready.clear();
        if let Some(partial) = s.partial.as_mut() {
            partial.buf = Vec::new();
        }
        let owed = s.unreturned;
        s.unreturned = 0;
        s.taken = 0;
        s.stopped = true;
        let ended = s.ended;
        push_credit(&mut self.control, stream.0, owed);
        if ended {
            // The other end is done with it already: just let it go.
            self.recv.remove(&stream.0);
        } else {
            self.control.push_back(ControlFrame::StopStream {
                stream: stream.0,
                reason,
            });
        }
        Ok(())
    }

    /// The next thing that happened on a stream: notices of resets first,
    /// then messages by class, highest first, each class in the order its
    /// messages completed.
    pub fn poll_event(&mut self) -> Option<MuxEvent> {
        if let Some(notice) = self.notices.pop_front() {
            return Some(notice);
        }
        for class in Class::ALL {
            while let Some(entry) = self.ready[class.index()].pop_front() {
                match entry {
                    ReadyEntry::End(id) => {
                        return Some(MuxEvent::Finished {
                            stream: StreamId(id),
                        })
                    }
                    ReadyEntry::Message(id) => {
                        if let Some(message) = self.take(id) {
                            return Some(MuxEvent::Message {
                                stream: StreamId(id),
                                class,
                                message,
                            });
                        }
                    }
                }
            }
        }
        None
    }

    /// Builds the content of the next record, at most `max_content` bytes
    /// (and never more than [`MAX_CONTENT_LEN`]). With `switch`, the content
    /// ends with a switch frame naming that handshake hash, once this end's
    /// first control message is out ([`Built::switched`]). `None` when there
    /// is nothing to send.
    pub fn build(
        &mut self,
        max_content: usize,
        switch: Option<&[u8; 32]>,
    ) -> Result<Option<Built>, MuxError> {
        self.check_failed()?;
        let max = max_content.min(MAX_CONTENT_LEN);
        let limit = max.saturating_sub(if switch.is_some() {
            SWITCH_FRAME_LEN
        } else {
            0
        });
        let mut out = Vec::new();
        let mut trace = None;
        if self.first_sent {
            self.emit_control(&mut out, limit);
        }
        while let Some(id) = self.pick(limit - out.len()) {
            self.emit_fragment(id, &mut out, limit, &mut trace);
        }
        if self.first_sent {
            self.emit_control(&mut out, limit);
        }
        let switched = match switch {
            Some(hash) if self.first_sent => {
                out.push(FRAME_SWITCH);
                out.extend_from_slice(hash);
                true
            }
            _ => false,
        };
        Ok((!out.is_empty()).then_some(Built {
            content: out,
            trace,
            switched,
        }))
    }

    /// Takes the content of a record from the other end. Returns the
    /// handshake hash of a switch frame, which ends the content when present.
    /// Any broken rule fails the multiplexer.
    pub fn receive(&mut self, content: &[u8]) -> Result<Option<[u8; 32]>, MuxError> {
        self.check_failed()?;
        let result = self.receive_frames(content);
        if result.is_err() {
            self.failed = true;
        }
        result
    }

    fn check_failed(&self) -> Result<(), MuxError> {
        if self.failed {
            Err(MuxError::Failed)
        } else {
            Ok(())
        }
    }

    fn emit_control(&mut self, out: &mut Vec<u8>, limit: usize) {
        while let Some(frame) = self.control.front() {
            if out.len() + frame.len() > limit {
                break;
            }
            frame.encode(out);
            self.control.pop_front();
        }
    }

    /// The stream whose fragment goes next into `room` bytes: the highest
    /// class first, streams of one class in turn.
    fn pick(&mut self, room: usize) -> Option<u32> {
        for class in Class::ALL {
            let turns = &mut self.rotation[class.index()];
            for _ in 0..turns.len() {
                let id = turns.pop_front()?;
                turns.push_back(id);
                if !self.first_sent && id != 0 {
                    continue;
                }
                let fits = self
                    .send
                    .get(&id)
                    .and_then(SendStream::next_frame_min)
                    .is_some_and(|min| min <= room);
                if fits {
                    return Some(id);
                }
            }
        }
        None
    }

    fn emit_fragment(
        &mut self,
        id: u32,
        out: &mut Vec<u8>,
        limit: usize,
        trace: &mut Option<TraceId>,
    ) {
        let room = limit - out.len();
        let Some(s) = self.send.get_mut(&id) else {
            return;
        };
        let open = !s.announced;
        let mut flags = if open { FLAG_OPEN } else { 0 };
        let mut completed = false;
        match s.queue.front() {
            None => {
                // A bare FIN: the stream ends between messages.
                flags |= FLAG_FIN;
                out.push(FRAME_STREAM);
                out.push(flags);
                out.extend_from_slice(&id.to_be_bytes());
                if open {
                    out.push(s.class.to_byte());
                }
                out.extend_from_slice(&0u16.to_be_bytes());
                s.fin_requested = false;
                s.ended = true;
            }
            Some(message) => {
                let total = message.bytes.len();
                let start = s.sent.is_none();
                let offset = s.sent.unwrap_or(0);
                let header = FRAGMENT_HEADER_LEN + usize::from(open) + if start { 4 } else { 0 };
                let take = (total - offset)
                    .min(room.saturating_sub(header))
                    .min(FRAGMENT_QUANTUM);
                completed = offset + take == total;
                let fin = completed && s.fin_requested && s.queue.len() == 1;
                if start {
                    flags |= FLAG_START;
                }
                if fin {
                    flags |= FLAG_FIN;
                }
                out.push(FRAME_STREAM);
                out.push(flags);
                out.extend_from_slice(&id.to_be_bytes());
                if open {
                    out.push(s.class.to_byte());
                }
                if start {
                    // A message is at most MAX_MESSAGE_LEN (4 MiB) bytes.
                    out.extend_from_slice(&(total as u32).to_be_bytes());
                    if trace.is_none() {
                        *trace = message.trace;
                    }
                }
                // A fragment is at most MAX_CONTENT_LEN bytes.
                out.extend_from_slice(&(take as u16).to_be_bytes());
                out.extend_from_slice(&message.bytes[offset..offset + take]);
                if start {
                    s.credit -= total as i64;
                }
                if completed {
                    s.queue.pop_front();
                    s.queued_bytes -= total;
                    s.sent = None;
                } else {
                    s.sent = Some(offset + take);
                }
                if fin {
                    s.fin_requested = false;
                    s.ended = true;
                }
            }
        }
        s.announced = true;
        if id == 0 && completed {
            self.first_sent = true;
        }
        self.maybe_retire_send(id);
    }

    /// Drops this end's stream once it ended and all its credit is back:
    /// the other end has let go of it too.
    fn maybe_retire_send(&mut self, id: u32) {
        let done = self
            .send
            .get(&id)
            .is_some_and(|s| id != 0 && s.ended && s.credit >= i64::from(STREAM_WINDOW));
        if done {
            self.retire_send(id);
        }
    }

    fn retire_send(&mut self, id: u32) {
        if let Some(s) = self.send.remove(&id) {
            self.rotation[s.class.index()].retain(|&other| other != id);
        }
    }

    /// Hands the caller the next message of the other end's stream `id`, and
    /// gives credit back for it.
    fn take(&mut self, id: u32) -> Option<Vec<u8>> {
        let s = self.recv.get_mut(&id)?;
        let message = s.ready.pop_front()?;
        s.taken += message.len() as u64;
        // Give credit back once a quarter of the window is owed, or at once
        // when the stream holds nothing more, so a sender waiting to start a
        // large message is never left hanging.
        if s.is_drained() || s.taken >= u64::from(STREAM_WINDOW / 4) {
            let owed = s.taken;
            s.unreturned -= owed;
            s.taken = 0;
            push_credit(&mut self.control, id, owed);
        }
        if id != 0 && s.ended && s.is_drained() && s.unreturned == 0 {
            self.recv.remove(&id);
        }
        Some(message)
    }

    fn receive_frames(&mut self, content: &[u8]) -> Result<Option<[u8; 32]>, MuxError> {
        let mut r = Reader { rest: content };
        let mut switch = None;
        while !r.rest.is_empty() {
            if switch.is_some() {
                return Err(MuxError::Violation("frames after a switch"));
            }
            match r.u8()? {
                FRAME_STREAM => {
                    let flags = r.u8()?;
                    let id = r.u32()?;
                    if flags & !(FLAG_OPEN | FLAG_START | FLAG_FIN) != 0 {
                        return Err(MuxError::Violation("unknown fragment flags"));
                    }
                    let class = if flags & FLAG_OPEN != 0 {
                        Some(r.u8()?)
                    } else {
                        None
                    };
                    let message_len = if flags & FLAG_START != 0 {
                        Some(r.u32()?)
                    } else {
                        None
                    };
                    let len = usize::from(r.u16()?);
                    let payload = r.take(len)?;
                    self.on_fragment(id, flags, class, message_len, payload)?;
                }
                FRAME_CREDIT => {
                    let id = r.u32()?;
                    let increment = r.u32()?;
                    self.on_credit(id, increment)?;
                }
                FRAME_RESET_STREAM => {
                    let id = r.u32()?;
                    let reason = r.u8()?;
                    self.on_reset(id, reason)?;
                }
                FRAME_STOP_STREAM => {
                    let id = r.u32()?;
                    let reason = r.u8()?;
                    self.on_stop(id, reason)?;
                }
                FRAME_SWITCH => {
                    if !self.peer_ready {
                        return Err(MuxError::Violation("a switch before the first message"));
                    }
                    let mut hash = [0u8; 32];
                    hash.copy_from_slice(r.take(32)?);
                    switch = Some(hash);
                }
                _ => return Err(MuxError::Violation("a frame of a type this version lacks")),
            }
        }
        Ok(switch)
    }

    fn on_fragment(
        &mut self,
        id: u32,
        flags: u8,
        class: Option<u8>,
        message_len: Option<u32>,
        payload: &[u8],
    ) -> Result<(), MuxError> {
        if !self.peer_ready && id != 0 {
            return Err(MuxError::Violation(
                "a stream other than the control stream before the first message",
            ));
        }
        let fin = flags & FLAG_FIN != 0;
        if let Some(class) = class {
            if id == 0 || id <= self.highest_remote {
                return Err(MuxError::Violation("a stream opened twice or out of order"));
            }
            let class = Class::from_byte(class)
                .filter(|&c| c != Class::Control)
                .ok_or(MuxError::Violation(
                    "a stream of a class this version lacks",
                ))?;
            if self.recv.len() >= MAX_STREAMS {
                return Err(MuxError::Violation("too many live streams"));
            }
            self.highest_remote = id;
            self.recv.insert(id, RecvStream::new(class));
        }
        let Some(s) = self.recv.get_mut(&id) else {
            return Err(MuxError::Violation(
                "a fragment on a stream that isn't open",
            ));
        };
        if s.ended {
            return Err(MuxError::Violation("a fragment after its stream ended"));
        }
        if id == 0 && fin {
            return Err(MuxError::Violation("the control stream ended"));
        }
        if payload.is_empty() && (!fin || message_len.is_some() || s.partial.is_some()) {
            return Err(MuxError::Violation(
                "an empty fragment that isn't a bare FIN",
            ));
        }
        if let Some(len) = message_len {
            if s.partial.is_some() {
                return Err(MuxError::Violation("a message started inside another"));
            }
            let len = len as usize;
            if len == 0 || len > MAX_MESSAGE_LEN {
                return Err(MuxError::Violation("a message length out of bounds"));
            }
            let len64 = len as u64;
            // The sender's rule seen from here: a message fits the credit,
            // or nothing was outstanding.
            if s.unreturned != 0 && s.unreturned + len64 > u64::from(STREAM_WINDOW) {
                return Err(MuxError::Violation("a message beyond its stream's credit"));
            }
            if s.stopped {
                // Counted, given back and dropped.
                push_credit(&mut self.control, id, len64);
            } else {
                s.unreturned += len64;
            }
            s.partial = Some(Partial {
                len,
                received: 0,
                buf: Vec::new(),
            });
        } else if !payload.is_empty() && s.partial.is_none() {
            return Err(MuxError::Violation("a fragment without a start"));
        }
        let mut completed = None;
        if let Some(partial) = s.partial.as_mut() {
            if payload.len() > partial.len - partial.received {
                return Err(MuxError::Violation("a fragment beyond its message"));
            }
            partial.received += payload.len();
            if !s.stopped {
                partial.buf.extend_from_slice(payload);
            }
            if partial.received == partial.len {
                completed = s.partial.take();
            }
        }
        let class = s.class;
        if let Some(partial) = completed {
            if !s.stopped {
                s.ready.push_back(partial.buf);
                self.ready[class.index()].push_back(ReadyEntry::Message(id));
            }
            if id == 0 {
                self.peer_ready = true;
            }
        }
        if fin {
            if s.partial.is_some() {
                return Err(MuxError::Violation("a stream ended inside a message"));
            }
            s.ended = true;
            let stopped = s.stopped;
            let gone = stopped || (s.is_drained() && s.unreturned == 0);
            if !stopped {
                self.ready[class.index()].push_back(ReadyEntry::End(id));
            }
            if gone {
                self.recv.remove(&id);
            }
        }
        Ok(())
    }

    fn on_credit(&mut self, id: u32, increment: u32) -> Result<(), MuxError> {
        if !self.peer_ready {
            return Err(MuxError::Violation("credit before the first message"));
        }
        if increment == 0 {
            return Err(MuxError::Violation("credit of 0 bytes"));
        }
        let Some(s) = self.send.get_mut(&id) else {
            return Err(MuxError::Violation("credit for a stream that isn't live"));
        };
        s.credit += i64::from(increment);
        if s.credit > i64::from(STREAM_WINDOW) {
            return Err(MuxError::Violation("credit beyond the window"));
        }
        self.maybe_retire_send(id);
        Ok(())
    }

    fn on_reset(&mut self, id: u32, reason: u8) -> Result<(), MuxError> {
        if !self.peer_ready {
            return Err(MuxError::Violation("a reset before the first message"));
        }
        if id == 0 {
            return Err(MuxError::Violation("the control stream was reset"));
        }
        let Some(s) = self.recv.get(&id) else {
            return Err(MuxError::Violation("a reset of a stream that isn't open"));
        };
        if s.ended {
            return Err(MuxError::Violation("a reset after its stream ended"));
        }
        let (owed, stopped) = (s.unreturned, s.stopped);
        self.recv.remove(&id);
        push_credit(&mut self.control, id, owed);
        if !stopped {
            self.notices.push_back(MuxEvent::Reset {
                stream: StreamId(id),
                reason,
            });
        }
        Ok(())
    }

    fn on_stop(&mut self, id: u32, reason: u8) -> Result<(), MuxError> {
        if !self.peer_ready {
            return Err(MuxError::Violation("a stop before the first message"));
        }
        if id == 0 {
            return Err(MuxError::Violation("the control stream was stopped"));
        }
        if id >= self.next_local {
            return Err(MuxError::Violation("a stop for a stream never opened"));
        }
        let Some(s) = self.send.get_mut(&id) else {
            // Ended and let go already.
            return Ok(());
        };
        if s.ended {
            return Ok(());
        }
        if !s.announced {
            return Err(MuxError::Violation("a stop for a stream never sent on"));
        }
        s.queue.clear();
        s.queued_bytes = 0;
        s.sent = None;
        s.fin_requested = false;
        s.ended = true;
        self.control
            .push_back(ControlFrame::ResetStream { stream: id, reason });
        self.notices.push_back(MuxEvent::Stopped {
            stream: StreamId(id),
            reason,
        });
        self.maybe_retire_send(id);
        Ok(())
    }
}

fn check_message_len(len: usize) -> Result<(), MuxError> {
    if len == 0 || len > MAX_MESSAGE_LEN {
        return Err(MuxError::MessageSize {
            len,
            max: MAX_MESSAGE_LEN,
        });
    }
    Ok(())
}

/// Queues a credit frame for `owed` bytes, if any are owed. A stream never
/// owes more than a message's length plus its window, which fits 32 bits.
fn push_credit(control: &mut VecDeque<ControlFrame>, stream: u32, owed: u64) {
    if owed > 0 {
        control.push_back(ControlFrame::Credit {
            stream,
            increment: u32::try_from(owed).unwrap_or(u32::MAX),
        });
    }
}

struct Reader<'a> {
    rest: &'a [u8],
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], MuxError> {
        if self.rest.len() < n {
            return Err(MuxError::Violation(
                "a frame runs past the end of its record",
            ));
        }
        let (head, tail) = self.rest.split_at(n);
        self.rest = tail;
        Ok(head)
    }

    fn u8(&mut self) -> Result<u8, MuxError> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> Result<u16, MuxError> {
        let mut b = [0u8; 2];
        b.copy_from_slice(self.take(2)?);
        Ok(u16::from_be_bytes(b))
    }

    fn u32(&mut self) -> Result<u32, MuxError> {
        let mut b = [0u8; 4];
        b.copy_from_slice(self.take(4)?);
        Ok(u32::from_be_bytes(b))
    }
}
