//! The link layer: ordered, acknowledged delivery of channel messages on one
//! hop, between an end and the relay.
//!
//! Each hop runs its own link: the desktop and the relay on one, the relay
//! and the host on the other. A link numbers the frames it sends, the other
//! side acknowledges them, and a frame that isn't acknowledged in time is
//! sent again, so the channel messages a link delivers arrive exactly once
//! and in the order they were sent, whatever the transport under it loses,
//! repeats or reorders.
//!
//! **Nothing is dropped silently.** The send queue is bounded, and so is
//! what the other side may send ahead of what this side has taken (the
//! window). A send past the queue's bound, a frame past the window, a
//! malformed frame, or a frame sent too often without an acknowledgement
//! resets the link: a [`Frame::Reset`] goes to the other side, both drop the
//! link, and the caller reconnects. Every channel on a link that resets is
//! gone with it.
//!
//! Every frame names the *channel* its message belongs to ([`ChannelId`]),
//! so several channels share one hop: a desktop talking to more than one
//! host, a host serving more than one desktop, and a new channel opened by a
//! re-handshake beside the one it replaces.
//!
//! The link is a state machine without I/O: the caller passes in the frames
//! the transport delivered and the time, and takes out the frames to send and
//! the time of the next timer. Frames are in cleartext; the relay reads them.
//! `docs/RELAY_PROTOCOL.md` section 8 gives every byte.

use std::collections::{BTreeMap, VecDeque};
use std::fmt;

use crate::bootstrap::{Id, MAX_ID_LEN};
use crate::channel::MAX_NOISE_MESSAGE_LEN;

/// The kind byte of a frame carrying a channel message.
pub const FRAME_MESSAGE: u8 = 0x01;

/// The kind byte of a frame closing a channel.
pub const FRAME_CLOSE: u8 = 0x02;

/// The kind byte of an acknowledgement on its own.
pub const FRAME_ACK: u8 = 0x03;

/// The kind byte of a reset, which ends the link.
pub const FRAME_RESET: u8 = 0x04;

/// The kind byte of a window probe: an acknowledgement that asks for one
/// back at once.
pub const FRAME_PROBE: u8 = 0x05;

/// The flag bit of a message frame that carries a trace ID.
pub const FLAG_TRACE: u8 = 0x01;

/// The flag bit of a message frame that carries an origin.
pub const FLAG_ORIGIN: u8 = 0x02;

/// The fixed header of a sequenced frame (message or close): kind, flags,
/// sequence number, acknowledgement, limit and channel ID.
pub const SEQUENCED_HEADER_LEN: usize = 1 + 1 + 8 + 8 + 8 + 4;

/// The length of a close frame.
pub const CLOSE_FRAME_LEN: usize = SEQUENCED_HEADER_LEN + 1;

/// The length of an acknowledgement or probe frame.
pub const ACK_FRAME_LEN: usize = 1 + 8 + 8;

/// The length of a reset frame.
pub const RESET_FRAME_LEN: usize = 2;

/// The length of a trace ID.
pub const TRACE_ID_LEN: usize = 16;

/// The longest channel message: a type byte and the longest Noise message.
pub const MAX_CHANNEL_MESSAGE_LEN: usize = 1 + MAX_NOISE_MESSAGE_LEN;

/// The longest frame: a message frame with a trace ID, the longest origin
/// and the longest channel message.
pub const MAX_FRAME_LEN: usize =
    SEQUENCED_HEADER_LEN + TRACE_ID_LEN + 1 + MAX_ID_LEN + MAX_CHANNEL_MESSAGE_LEN;

/// A channel on a hop. The end that opens a channel picks its ID on its own
/// hop; the relay picks the ID the same channel has on the other hop.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ChannelId(pub u32);

/// A cleartext ID that follows one command across the desktop, the relay and
/// the host, for tracing. It says nothing about what the command is.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct TraceId(pub [u8; TRACE_ID_LEN]);

impl fmt::Debug for TraceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("TraceId(")?;
        for byte in &self.0 {
            write!(f, "{byte:02x}")?;
        }
        f.write_str(")")
    }
}

/// Why a channel was closed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CloseReason {
    /// The end is done with the channel: it moved to a new one, or the
    /// conversation ended.
    Done,
    /// The relay can't reach the other end: its hop went away or reset.
    Unreachable,
    /// The relay refused to carry the channel.
    Refused,
    /// The channel failed at an end: a record that didn't open, a broken
    /// rule above the channel.
    Failed,
    /// A reason this version doesn't name. Read as a close.
    Other(u8),
}

impl CloseReason {
    /// The reason's byte.
    pub fn to_byte(self) -> u8 {
        match self {
            Self::Done => 0,
            Self::Unreachable => 1,
            Self::Refused => 2,
            Self::Failed => 3,
            Self::Other(byte) => byte,
        }
    }

    /// The reason a byte names.
    pub fn from_byte(byte: u8) -> Self {
        match byte {
            0 => Self::Done,
            1 => Self::Unreachable,
            2 => Self::Refused,
            3 => Self::Failed,
            other => Self::Other(other),
        }
    }
}

/// Why a link was reset.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ResetReason {
    /// The side is closing the link on purpose.
    Closing,
    /// The side's send queue was full.
    Overflow,
    /// The other side sent a frame beyond the window it was given.
    WindowExceeded,
    /// The other side sent a malformed frame or broke a rule of the link.
    Malformed,
    /// A frame went unacknowledged through every retransmission.
    Timeout,
    /// A reason this version doesn't name. Read as a reset.
    Other(u8),
}

impl ResetReason {
    /// The reason's byte.
    pub fn to_byte(self) -> u8 {
        match self {
            Self::Closing => 0,
            Self::Overflow => 1,
            Self::WindowExceeded => 2,
            Self::Malformed => 3,
            Self::Timeout => 4,
            Self::Other(byte) => byte,
        }
    }

    /// The reason a byte names.
    pub fn from_byte(byte: u8) -> Self {
        match byte {
            0 => Self::Closing,
            1 => Self::Overflow,
            2 => Self::WindowExceeded,
            3 => Self::Malformed,
            4 => Self::Timeout,
            other => Self::Other(other),
        }
    }
}

/// Why a frame can't be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum FrameError {
    #[error("an empty frame")]
    Empty,
    #[error("a frame of kind {0:#04x}, which this version doesn't define")]
    UnknownKind(u8),
    #[error("the frame ends early")]
    Truncated,
    #[error("the frame is {len} bytes, above the limit of {max}")]
    TooLarge { len: usize, max: usize },
    #[error("the frame is malformed: {0}")]
    Malformed(&'static str),
}

/// One frame on a hop.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Frame {
    /// A channel message, sequenced.
    Message {
        seq: u64,
        ack: u64,
        limit: u64,
        channel: ChannelId,
        trace: Option<TraceId>,
        /// The device the frame came from, stamped by the relay on frames
        /// it forwards to the host. An end never sets it.
        origin: Option<Id>,
        message: Vec<u8>,
    },
    /// The end of a channel, sequenced.
    Close {
        seq: u64,
        ack: u64,
        limit: u64,
        channel: ChannelId,
        reason: CloseReason,
    },
    /// An acknowledgement and a window on their own.
    Ack { ack: u64, limit: u64 },
    /// An acknowledgement that asks the other side to answer with its own at
    /// once: sent by a side whose window is closed and that has nothing in
    /// flight, in case the update that opened it was lost.
    Probe { ack: u64, limit: u64 },
    /// The end of the link.
    Reset { reason: ResetReason },
}

impl Frame {
    /// The frame's bytes.
    pub fn encode(&self) -> Vec<u8> {
        match self {
            Self::Message {
                seq,
                ack,
                limit,
                channel,
                trace,
                origin,
                message,
            } => {
                let mut flags = 0;
                if trace.is_some() {
                    flags |= FLAG_TRACE;
                }
                if origin.is_some() {
                    flags |= FLAG_ORIGIN;
                }
                let extra = trace.map_or(0, |_| TRACE_ID_LEN)
                    + origin.as_ref().map_or(0, |o| 1 + o.as_bytes().len());
                let mut out = Vec::with_capacity(SEQUENCED_HEADER_LEN + extra + message.len());
                put_sequenced_header(&mut out, FRAME_MESSAGE, flags, *seq, *ack, *limit, *channel);
                if let Some(trace) = trace {
                    out.extend_from_slice(&trace.0);
                }
                if let Some(origin) = origin {
                    // An `Id` is at most MAX_ID_LEN (64) bytes.
                    out.push(origin.as_bytes().len() as u8);
                    out.extend_from_slice(origin.as_bytes());
                }
                out.extend_from_slice(message);
                out
            }
            Self::Close {
                seq,
                ack,
                limit,
                channel,
                reason,
            } => {
                let mut out = Vec::with_capacity(CLOSE_FRAME_LEN);
                put_sequenced_header(&mut out, FRAME_CLOSE, 0, *seq, *ack, *limit, *channel);
                out.push(reason.to_byte());
                out
            }
            Self::Ack { ack, limit } | Self::Probe { ack, limit } => {
                let kind = if matches!(self, Self::Ack { .. }) {
                    FRAME_ACK
                } else {
                    FRAME_PROBE
                };
                let mut out = Vec::with_capacity(ACK_FRAME_LEN);
                out.push(kind);
                out.extend_from_slice(&ack.to_be_bytes());
                out.extend_from_slice(&limit.to_be_bytes());
                out
            }
            Self::Reset { reason } => vec![FRAME_RESET, reason.to_byte()],
        }
    }

    /// The frame in `bytes`. Every byte must be accounted for: a frame with
    /// bytes left over, a flag this version doesn't define, or an
    /// acknowledgement beyond its own limit is malformed.
    pub fn decode(bytes: &[u8]) -> Result<Self, FrameError> {
        if bytes.len() > MAX_FRAME_LEN {
            return Err(FrameError::TooLarge {
                len: bytes.len(),
                max: MAX_FRAME_LEN,
            });
        }
        let Some(&kind) = bytes.first() else {
            return Err(FrameError::Empty);
        };
        let mut r = Cursor { rest: &bytes[1..] };
        let frame = match kind {
            FRAME_MESSAGE | FRAME_CLOSE => {
                let flags = r.u8()?;
                let seq = r.u64()?;
                let ack = r.u64()?;
                let limit = r.u64()?;
                let channel = ChannelId(r.u32()?);
                if ack > limit {
                    return Err(FrameError::Malformed("an acknowledgement beyond its limit"));
                }
                if kind == FRAME_CLOSE {
                    if flags != 0 {
                        return Err(FrameError::Malformed("a close frame with flags"));
                    }
                    let reason = CloseReason::from_byte(r.u8()?);
                    r.end()?;
                    Self::Close {
                        seq,
                        ack,
                        limit,
                        channel,
                        reason,
                    }
                } else {
                    if flags & !(FLAG_TRACE | FLAG_ORIGIN) != 0 {
                        return Err(FrameError::Malformed("unknown flag bits"));
                    }
                    let trace = if flags & FLAG_TRACE != 0 {
                        let mut id = [0u8; TRACE_ID_LEN];
                        id.copy_from_slice(r.take(TRACE_ID_LEN)?);
                        Some(TraceId(id))
                    } else {
                        None
                    };
                    let origin = if flags & FLAG_ORIGIN != 0 {
                        let len = usize::from(r.u8()?);
                        let bytes = r.take(len)?;
                        Some(
                            Id::new(bytes)
                                .map_err(|_| FrameError::Malformed("an origin of 0 bytes"))?,
                        )
                    } else {
                        None
                    };
                    let message = r.rest.to_vec();
                    if message.is_empty() || message.len() > MAX_CHANNEL_MESSAGE_LEN {
                        return Err(FrameError::Malformed(
                            "a channel message must be 1 to 65,536 bytes",
                        ));
                    }
                    Self::Message {
                        seq,
                        ack,
                        limit,
                        channel,
                        trace,
                        origin,
                        message,
                    }
                }
            }
            FRAME_ACK | FRAME_PROBE => {
                let ack = r.u64()?;
                let limit = r.u64()?;
                r.end()?;
                if ack > limit {
                    return Err(FrameError::Malformed("an acknowledgement beyond its limit"));
                }
                if kind == FRAME_ACK {
                    Self::Ack { ack, limit }
                } else {
                    Self::Probe { ack, limit }
                }
            }
            FRAME_RESET => {
                let reason = ResetReason::from_byte(r.u8()?);
                r.end()?;
                Self::Reset { reason }
            }
            other => return Err(FrameError::UnknownKind(other)),
        };
        Ok(frame)
    }
}

fn put_sequenced_header(
    out: &mut Vec<u8>,
    kind: u8,
    flags: u8,
    seq: u64,
    ack: u64,
    limit: u64,
    channel: ChannelId,
) {
    out.push(kind);
    out.push(flags);
    out.extend_from_slice(&seq.to_be_bytes());
    out.extend_from_slice(&ack.to_be_bytes());
    out.extend_from_slice(&limit.to_be_bytes());
    out.extend_from_slice(&channel.0.to_be_bytes());
}

struct Cursor<'a> {
    rest: &'a [u8],
}

impl<'a> Cursor<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], FrameError> {
        if self.rest.len() < n {
            return Err(FrameError::Truncated);
        }
        let (head, tail) = self.rest.split_at(n);
        self.rest = tail;
        Ok(head)
    }

    fn u8(&mut self) -> Result<u8, FrameError> {
        Ok(self.take(1)?[0])
    }

    fn u32(&mut self) -> Result<u32, FrameError> {
        let mut b = [0u8; 4];
        b.copy_from_slice(self.take(4)?);
        Ok(u32::from_be_bytes(b))
    }

    fn u64(&mut self) -> Result<u64, FrameError> {
        let mut b = [0u8; 8];
        b.copy_from_slice(self.take(8)?);
        Ok(u64::from_be_bytes(b))
    }

    fn end(&self) -> Result<(), FrameError> {
        if self.rest.is_empty() {
            Ok(())
        } else {
            Err(FrameError::Malformed("bytes after the end of the frame"))
        }
    }
}

/// A link's limits and timers. Both sides of a hop choose their own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LinkConfig {
    /// How many frames the other side may send beyond the last one this
    /// side's caller took: out-of-order frames held back and in-order frames
    /// not yet taken together. At least 1.
    pub receive_window: u32,
    /// The most frames waiting to be sent or acknowledged. A send beyond it
    /// resets the link.
    pub max_send_frames: usize,
    /// The most bytes of channel messages waiting to be sent or
    /// acknowledged. A send beyond it resets the link.
    pub max_send_bytes: usize,
    /// The retransmission timeout before a round trip has been measured.
    pub initial_rto_ms: u64,
    /// The shortest retransmission timeout.
    pub min_rto_ms: u64,
    /// The longest retransmission timeout, backoff included.
    pub max_rto_ms: u64,
    /// How many times one frame is sent again before the link gives up and
    /// resets.
    pub max_retransmissions: u32,
    /// How long an acknowledgement may wait for a frame to ride on.
    pub ack_delay_ms: u64,
}

impl Default for LinkConfig {
    fn default() -> Self {
        Self {
            receive_window: 64,
            max_send_frames: 1024,
            max_send_bytes: 16 * 1024 * 1024,
            initial_rto_ms: 1_000,
            min_rto_ms: 200,
            max_rto_ms: 30_000,
            max_retransmissions: 10,
            ack_delay_ms: 20,
        }
    }
}

/// Why a link can't be used, or can't take a send.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum LinkError {
    #[error("this side reset the link ({0:?})")]
    Reset(ResetReason),
    #[error("the other side reset the link ({0:?})")]
    PeerReset(ResetReason),
    #[error("a channel message must be 1 to {max} bytes, not {len}")]
    MessageSize { len: usize, max: usize },
}

/// What the link delivered: the next frame of a channel, in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Delivery {
    pub channel: ChannelId,
    pub body: Delivered,
}

/// The content of a [`Delivery`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Delivered {
    /// A channel message.
    Message {
        message: Vec<u8>,
        trace: Option<TraceId>,
        origin: Option<Id>,
    },
    /// The channel is closed: nothing more arrives on it.
    Close(CloseReason),
}

/// What to send on a link.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outgoing {
    /// A channel message. Only the relay sets `origin`.
    Message {
        channel: ChannelId,
        message: Vec<u8>,
        trace: Option<TraceId>,
        origin: Option<Id>,
    },
    /// Closes a channel.
    Close {
        channel: ChannelId,
        reason: CloseReason,
    },
}

impl Outgoing {
    /// A channel message with no trace and no origin.
    pub fn message(channel: ChannelId, message: Vec<u8>) -> Self {
        Self::Message {
            channel,
            message,
            trace: None,
            origin: None,
        }
    }

    fn len(&self) -> usize {
        match self {
            Self::Message { message, .. } => message.len(),
            Self::Close { .. } => 1,
        }
    }
}

/// A frame waiting to be sent or acknowledged.
#[derive(Debug)]
struct Pending {
    seq: u64,
    body: Outgoing,
    /// When it was first sent, for the round-trip estimate.
    first_sent_ms: u64,
    /// When it is due to be sent again.
    retransmit_at_ms: u64,
    transmissions: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Open,
    /// This side reset the link; the reset frame hasn't been sent yet.
    Resetting(ResetReason),
    /// The link is over. When this side reset it, a frame that still
    /// arrives is answered with another reset.
    Closed {
        reason: ResetReason,
        by_peer: bool,
    },
}

/// One side of a link on one hop.
#[derive(Debug)]
pub struct Link {
    config: LinkConfig,
    state: State,

    // Sending.
    /// Frames sent or waiting, in order of sequence number. The first is the
    /// oldest unacknowledged one.
    outgoing: VecDeque<Pending>,
    outgoing_bytes: usize,
    /// The sequence number the next new frame gets.
    next_seq: u64,
    /// The sequence number of the first frame never sent.
    next_unsent: u64,
    /// Every frame below this is acknowledged.
    acked: u64,
    /// The other side accepts frames below this.
    peer_limit: u64,

    // Receiving.
    /// The sequence number of the next frame in order.
    expected: u64,
    /// Frames that arrived ahead of `expected`.
    out_of_order: BTreeMap<u64, Delivery>,
    /// Frames in order, not yet taken by the caller.
    ready: VecDeque<Delivery>,
    /// How many frames the caller took.
    taken: u64,
    /// The limit last sent to the other side.
    advertised_limit: u64,
    /// When an acknowledgement is due, if one is owed.
    ack_due_ms: Option<u64>,
    /// A reset to send in answer to a frame that arrived after this side
    /// reset the link.
    reset_reply_due: bool,
    /// When to probe a closed window, while one is closed.
    probe_at_ms: Option<u64>,
    probes: u32,

    // Round-trip estimate (RFC 6298), in milliseconds.
    srtt_ms: Option<u64>,
    rttvar_ms: u64,
    rto_ms: u64,
}

impl Link {
    /// A new link, as the transport under it connects.
    pub fn new(config: LinkConfig) -> Self {
        let config = LinkConfig {
            receive_window: config.receive_window.max(1),
            ..config
        };
        Self {
            config,
            state: State::Open,
            outgoing: VecDeque::new(),
            outgoing_bytes: 0,
            next_seq: 0,
            next_unsent: 0,
            acked: 0,
            // Until the other side says otherwise, it accepts one frame.
            peer_limit: 1,
            expected: 0,
            out_of_order: BTreeMap::new(),
            ready: VecDeque::new(),
            taken: 0,
            advertised_limit: 0,
            // The first acknowledgement opens the other side's window.
            ack_due_ms: Some(0),
            reset_reply_due: false,
            probe_at_ms: None,
            probes: 0,
            srtt_ms: None,
            rttvar_ms: 0,
            rto_ms: config
                .initial_rto_ms
                .clamp(config.min_rto_ms, config.max_rto_ms),
        }
    }

    /// The link's limits and timers.
    pub fn config(&self) -> &LinkConfig {
        &self.config
    }

    /// Whether the link can still carry frames.
    pub fn is_open(&self) -> bool {
        self.state == State::Open
    }

    /// Why the link ended, if it did.
    pub fn error(&self) -> Option<LinkError> {
        match self.state {
            State::Open => None,
            State::Resetting(reason)
            | State::Closed {
                reason,
                by_peer: false,
            } => Some(LinkError::Reset(reason)),
            State::Closed {
                reason,
                by_peer: true,
            } => Some(LinkError::PeerReset(reason)),
        }
    }

    /// Whether everything sent was acknowledged and nothing waits to be
    /// sent: the moment to close the link on purpose.
    pub fn is_idle(&self) -> bool {
        self.outgoing.is_empty()
    }

    /// How many more frames the send queue takes before a send resets the
    /// link.
    pub fn send_room(&self) -> usize {
        if self.outgoing_bytes >= self.config.max_send_bytes {
            return 0;
        }
        self.config
            .max_send_frames
            .saturating_sub(self.outgoing.len())
    }

    /// How many new frames the other side accepts right now. A caller that
    /// produces no more than this keeps its queue short, so what it sends
    /// next isn't stuck behind what it sent before.
    pub fn window_room(&self) -> usize {
        let room = self.peer_limit.saturating_sub(self.next_seq);
        usize::try_from(room)
            .unwrap_or(usize::MAX)
            .min(self.send_room())
    }

    /// Queues a frame. A send past the queue's bounds resets the link (the
    /// frame is never dropped silently): check [`Link::send_room`] first.
    pub fn send(&mut self, frame: Outgoing) -> Result<(), LinkError> {
        if let Some(error) = self.error() {
            return Err(error);
        }
        if let Outgoing::Message { message, .. } = &frame {
            if message.is_empty() || message.len() > MAX_CHANNEL_MESSAGE_LEN {
                return Err(LinkError::MessageSize {
                    len: message.len(),
                    max: MAX_CHANNEL_MESSAGE_LEN,
                });
            }
        }
        let len = frame.len();
        if self.outgoing.len() >= self.config.max_send_frames
            || self.outgoing_bytes + len > self.config.max_send_bytes
        {
            return Err(self.reset(ResetReason::Overflow));
        }
        self.outgoing.push_back(Pending {
            seq: self.next_seq,
            body: frame,
            first_sent_ms: 0,
            retransmit_at_ms: 0,
            transmissions: 0,
        });
        self.outgoing_bytes += len;
        self.next_seq += 1;
        Ok(())
    }

    /// Resets the link: the next frame sent is a reset, and nothing after
    /// it. Returns the error the link now reports.
    pub fn reset(&mut self, reason: ResetReason) -> LinkError {
        if self.state == State::Open {
            self.state = State::Resetting(reason);
        }
        self.error().unwrap_or(LinkError::Reset(reason))
    }

    /// Takes a frame the transport delivered.
    pub fn receive(&mut self, bytes: &[u8], now_ms: u64) -> Result<(), LinkError> {
        match self.state {
            State::Open => {}
            State::Closed { by_peer: false, .. } => {
                // The other side still sends: answer with the reset again.
                if matches!(bytes.first(), Some(&(FRAME_MESSAGE | FRAME_CLOSE))) {
                    self.reset_reply_due = true;
                }
                return Err(self
                    .error()
                    .unwrap_or(LinkError::Reset(ResetReason::Closing)));
            }
            _ => {
                return Err(self
                    .error()
                    .unwrap_or(LinkError::Reset(ResetReason::Closing)))
            }
        }
        let frame = match Frame::decode(bytes) {
            Ok(frame) => frame,
            Err(_) => return Err(self.reset(ResetReason::Malformed)),
        };
        let result = match frame {
            Frame::Reset { reason } => {
                self.state = State::Closed {
                    reason,
                    by_peer: true,
                };
                self.outgoing.clear();
                self.outgoing_bytes = 0;
                return Err(LinkError::PeerReset(reason));
            }
            Frame::Ack { ack, limit } => self.on_ack(ack, limit, now_ms),
            Frame::Probe { ack, limit } => self.on_ack(ack, limit, now_ms).map(|()| {
                self.ack_due_ms = Some(now_ms);
            }),
            Frame::Message {
                seq,
                ack,
                limit,
                channel,
                trace,
                origin,
                message,
            } => self.on_ack(ack, limit, now_ms).and_then(|()| {
                let body = Delivered::Message {
                    message,
                    trace,
                    origin,
                };
                self.on_sequenced(seq, Delivery { channel, body }, now_ms)
            }),
            Frame::Close {
                seq,
                ack,
                limit,
                channel,
                reason,
            } => self.on_ack(ack, limit, now_ms).and_then(|()| {
                let body = Delivered::Close(reason);
                self.on_sequenced(seq, Delivery { channel, body }, now_ms)
            }),
        };
        result.map_err(|reason| self.reset(reason))
    }

    /// The next frame delivered in order, if any. Taking it makes room in
    /// the window for one more.
    pub fn poll_delivery(&mut self) -> Option<Delivery> {
        let delivery = self.ready.pop_front()?;
        self.taken += 1;
        // Tell the other side about the room once half the window opened up.
        let limit = self.limit();
        let half = u64::from(self.config.receive_window.div_ceil(2));
        if limit - self.advertised_limit >= half {
            self.ack_due_ms = Some(0);
        }
        Some(delivery)
    }

    /// The next frame to put on the transport, at `now_ms`. Call it after
    /// every send, receive and delivery taken, and whenever the time reaches
    /// [`Link::next_timeout`], until it returns `None`.
    pub fn poll_transmit(&mut self, now_ms: u64) -> Option<Vec<u8>> {
        match self.state {
            State::Open => {}
            State::Resetting(reason) => {
                self.state = State::Closed {
                    reason,
                    by_peer: false,
                };
                self.outgoing.clear();
                self.outgoing_bytes = 0;
                return Some(Frame::Reset { reason }.encode());
            }
            State::Closed {
                reason,
                by_peer: false,
            } if self.reset_reply_due => {
                self.reset_reply_due = false;
                return Some(Frame::Reset { reason }.encode());
            }
            State::Closed { .. } => return None,
        }

        // A frame whose timer ran out goes again, the oldest first.
        let due = self
            .outgoing
            .iter()
            .take_while(|p| p.seq < self.next_unsent)
            .position(|p| p.retransmit_at_ms <= now_ms);
        if let Some(index) = due {
            if self.outgoing[index].transmissions > self.config.max_retransmissions {
                self.reset(ResetReason::Timeout);
                return self.poll_transmit(now_ms);
            }
            let backoff = self.backoff(self.outgoing[index].transmissions);
            let pending = &mut self.outgoing[index];
            pending.transmissions += 1;
            pending.retransmit_at_ms = now_ms.saturating_add(backoff);
            return Some(self.encode_pending(index));
        }

        // Then a new frame, if the other side has room for it.
        if self.next_unsent < self.peer_limit {
            let index = usize::try_from(self.next_unsent - self.acked).unwrap_or(usize::MAX);
            if index < self.outgoing.len() {
                let rto = self.rto_ms;
                let pending = &mut self.outgoing[index];
                pending.first_sent_ms = now_ms;
                pending.retransmit_at_ms = now_ms.saturating_add(rto);
                pending.transmissions = 1;
                self.next_unsent += 1;
                return Some(self.encode_pending(index));
            }
        }

        // Then a probe, when the other side's window is closed and nothing
        // is in flight to bring its update: the update may have been lost.
        let window_closed = self.next_unsent < self.next_seq
            && self.next_unsent >= self.peer_limit
            && self.next_unsent == self.acked;
        if !window_closed {
            self.probe_at_ms = None;
            self.probes = 0;
        } else if self.probe_at_ms.is_none() {
            self.probe_at_ms = Some(now_ms.saturating_add(self.rto_ms));
        }
        if self.probe_at_ms.is_some_and(|due| due <= now_ms) {
            self.probes += 1;
            self.probe_at_ms = Some(now_ms.saturating_add(self.backoff(self.probes)));
            let limit = self.limit();
            self.ack_due_ms = None;
            self.advertised_limit = limit;
            return Some(
                Frame::Probe {
                    ack: self.expected,
                    limit,
                }
                .encode(),
            );
        }

        // Then an acknowledgement on its own, once it is due.
        if self.ack_due_ms.is_some_and(|due| due <= now_ms) {
            let limit = self.limit();
            self.ack_due_ms = None;
            self.advertised_limit = limit;
            return Some(
                Frame::Ack {
                    ack: self.expected,
                    limit,
                }
                .encode(),
            );
        }
        None
    }

    /// When [`Link::poll_transmit`] next has something to send even if
    /// nothing else happens: a retransmission, a probe or a delayed
    /// acknowledgement.
    pub fn next_timeout(&self) -> Option<u64> {
        match self.state {
            State::Open => {}
            State::Resetting(_) => return Some(0),
            State::Closed { by_peer: false, .. } if self.reset_reply_due => return Some(0),
            State::Closed { .. } => return None,
        }
        let retransmit = self
            .outgoing
            .iter()
            .take_while(|p| p.seq < self.next_unsent)
            .map(|p| p.retransmit_at_ms)
            .min();
        [retransmit, self.probe_at_ms, self.ack_due_ms]
            .into_iter()
            .flatten()
            .min()
    }

    /// The limit this side gives the other: frames below it are accepted.
    fn limit(&self) -> u64 {
        self.taken + u64::from(self.config.receive_window)
    }

    fn backoff(&self, transmissions: u32) -> u64 {
        let shift = transmissions.min(16);
        self.rto_ms
            .saturating_mul(1u64 << shift)
            .min(self.config.max_rto_ms)
    }

    fn encode_pending(&mut self, index: usize) -> Vec<u8> {
        let ack = self.expected;
        let limit = self.limit();
        self.ack_due_ms = None;
        self.advertised_limit = limit;
        let pending = &self.outgoing[index];
        let frame = match &pending.body {
            Outgoing::Message {
                channel,
                message,
                trace,
                origin,
            } => Frame::Message {
                seq: pending.seq,
                ack,
                limit,
                channel: *channel,
                trace: *trace,
                origin: origin.clone(),
                message: message.clone(),
            },
            Outgoing::Close { channel, reason } => Frame::Close {
                seq: pending.seq,
                ack,
                limit,
                channel: *channel,
                reason: *reason,
            },
        };
        frame.encode()
    }

    fn on_ack(&mut self, ack: u64, limit: u64, now_ms: u64) -> Result<(), ResetReason> {
        if ack > self.next_unsent {
            // It acknowledges a frame this side never sent.
            return Err(ResetReason::Malformed);
        }
        if ack > self.acked {
            let mut sample = None;
            while self.outgoing.front().is_some_and(|p| p.seq < ack) {
                if let Some(pending) = self.outgoing.pop_front() {
                    self.outgoing_bytes -= pending.body.len();
                    // Karn: only a frame sent once gives a clean sample.
                    sample = (pending.transmissions == 1)
                        .then(|| now_ms.saturating_sub(pending.first_sent_ms));
                }
            }
            self.acked = ack;
            if let Some(sample) = sample {
                self.update_rtt(sample);
            }
        }
        // A limit never shrinks; an older, lower one arrived late.
        self.peer_limit = self.peer_limit.max(limit);
        Ok(())
    }

    fn on_sequenced(
        &mut self,
        seq: u64,
        delivery: Delivery,
        now_ms: u64,
    ) -> Result<(), ResetReason> {
        if seq >= self.limit() {
            return Err(ResetReason::WindowExceeded);
        }
        if seq < self.expected || self.out_of_order.contains_key(&seq) {
            // A repeat: the acknowledgement was lost or is still on its way.
            self.ack_due_ms = Some(now_ms);
            return Ok(());
        }
        if seq > self.expected {
            // A gap: acknowledge at once, so the other side resends sooner.
            self.out_of_order.insert(seq, delivery);
            self.ack_due_ms = Some(now_ms);
            return Ok(());
        }
        self.ready.push_back(delivery);
        self.expected += 1;
        let filled_gap = !self.out_of_order.is_empty();
        while let Some(next) = self.out_of_order.remove(&self.expected) {
            self.ready.push_back(next);
            self.expected += 1;
        }
        let delayed = now_ms.saturating_add(self.config.ack_delay_ms);
        self.ack_due_ms = Some(match (filled_gap, self.ack_due_ms) {
            (true, _) => now_ms,
            (false, Some(due)) => due.min(delayed),
            (false, None) => delayed,
        });
        Ok(())
    }

    fn update_rtt(&mut self, sample: u64) {
        match self.srtt_ms {
            None => {
                self.srtt_ms = Some(sample);
                self.rttvar_ms = sample / 2;
            }
            Some(srtt) => {
                self.rttvar_ms = (3 * self.rttvar_ms + srtt.abs_diff(sample)) / 4;
                self.srtt_ms = Some((7 * srtt + sample) / 8);
            }
        }
        let srtt = self.srtt_ms.unwrap_or(sample);
        self.rto_ms = srtt
            .saturating_add((4 * self.rttvar_ms).max(1))
            .clamp(self.config.min_rto_ms, self.config.max_rto_ms);
    }
}
