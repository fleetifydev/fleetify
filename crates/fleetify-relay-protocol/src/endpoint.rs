//! One end of a conversation: the open channel, the streams inside it, the
//! fixed tick that sends them, and the move to a new channel when the old one
//! is due for a re-handshake.
//!
//! An [`Endpoint`] sits between the link (which carries channel messages on a
//! hop, [`crate::link`]) and the schema (which reads and writes messages,
//! [`crate::peer`]):
//!
//! - **Out.** The caller queues schema messages ([`Endpoint::send`]). On each
//!   tick of a fixed clock ([`Endpoint::tick`]) the endpoint builds records
//!   from what is queued, highest priority first, pads each to a size
//!   bucket, seals it, and hands it back with the channel ID to send it on.
//!   Sending only on the tick coalesces what was written between two ticks
//!   and hides when, inside a tick, each piece was written.
//! - **In.** The caller passes each record the link delivered
//!   ([`Endpoint::receive`]) and takes whole messages out
//!   ([`Endpoint::poll_event`]).
//! - **Rekeying.** Keys move forward in-band as the channel's policy says
//!   ([`crate::channel::RekeyPolicy`]). Once [`Endpoint::rehandshake_due`]
//!   turns true, the desktop opens a new channel beside the current one and
//!   hands it over ([`Endpoint::switch_to`]); the two ends then move their
//!   streams to it without losing or repeating a byte, and the old channel is
//!   closed. A reconnect never carries an endpoint over: the new connection
//!   gets a new channel and a new endpoint, and the conversation starts
//!   again from the capabilities.
//!
//! **The switch.** The desktop's last record on the old channel ends with a
//! switch frame naming the new channel's handshake hash; everything after it
//! goes on the new channel. The host, on reading it, finds the new channel
//! with that hash, sends its own switch frame as its last record on the old
//! channel, and moves too. When the desktop reads the host's switch frame,
//! the old channel is done and the desktop closes it on the link. Records
//! of the new channel never arrive before the other end's switch frame on
//! the old one, since the relay forwards one hop's frames to the other in
//! the order it got them.

use std::collections::VecDeque;

use crate::channel::{ChannelError, MessageType, Transport};
use crate::link::{ChannelId, TraceId};
use crate::mux::{
    unpad, Built, Class, Mux, MuxConfig, MuxError, MuxEvent, Padding, StreamId, MAX_CONTENT_LEN,
};

/// An endpoint's settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EndpointConfig {
    /// The tick, in milliseconds of the caller's clock. Records go out only
    /// on a tick; 0 sends whenever [`Endpoint::tick`] is called.
    pub tick_ms: u64,
    /// The size buckets record data is padded to.
    pub padding: Padding,
    pub mux: MuxConfig,
}

impl Default for EndpointConfig {
    fn default() -> Self {
        Self {
            tick_ms: 50,
            padding: Padding::default(),
            mux: MuxConfig::default(),
        }
    }
}

/// A sealed record to send on the link.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutRecord {
    pub channel: ChannelId,
    /// The channel message: type `05`, then the sealed record.
    pub message: Vec<u8>,
    /// The trace ID for the link frame, when a traced message starts in
    /// this record.
    pub trace: Option<TraceId>,
}

/// What happened at an endpoint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EndpointEvent {
    /// A message, the end of a stream, or a reset.
    Stream(MuxEvent),
    /// The other end (the desktop) moves to the new channel whose
    /// handshake hash this is. Find that channel and pass it to
    /// [`Endpoint::switch_to`] before handing this endpoint another record.
    SwitchRequested { handshake_hash: [u8; 32] },
    /// The endpoint is done with `channel`. The desktop closes it on the
    /// link; the host just forgets it.
    Retired { channel: ChannelId },
}

/// Why an endpoint refused a call, or failed.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum EndpointError {
    #[error("channel: {0}")]
    Channel(#[from] ChannelError),
    #[error("streams: {0}")]
    Mux(#[from] MuxError),
    #[error("a channel message other than a record arrived on an open channel")]
    NotARecord,
    #[error("channel {0:?} isn't one this endpoint reads now")]
    UnknownChannel(ChannelId),
    #[error("the channel switch broke its rules: {0}")]
    Switch(&'static str),
    #[error("the endpoint failed earlier and can't be used")]
    Failed,
}

#[derive(Debug)]
struct Slot {
    channel: ChannelId,
    transport: Transport,
}

#[derive(Debug)]
enum Switch {
    Idle,
    /// Desktop: the new channel is open; the next record carries the switch
    /// frame on the current channel.
    Ready(Slot),
    /// Desktop: the switch frame went; this is the old channel, read until
    /// the host's switch frame arrives on it.
    Sent(Slot),
    /// Host: the desktop's switch frame arrived, naming this hash. Nothing
    /// more arrives on the current channel.
    Requested([u8; 32]),
    /// Host: the new channel is attached and read; the next record carries
    /// this end's switch frame on the current channel.
    Answer(Slot),
}

#[derive(Debug, Clone, Copy)]
enum Source {
    Current,
    Old,
    Next,
}

/// One end of a conversation over a channel, and the channels that replace
/// it.
#[derive(Debug)]
pub struct Endpoint {
    config: EndpointConfig,
    mux: Mux,
    current: Slot,
    switch: Switch,
    /// The stream [`Endpoint::send`] uses for each class.
    class_streams: [Option<StreamId>; 4],
    events: VecDeque<EndpointEvent>,
    next_tick_ms: u64,
    failed: bool,
}

impl Endpoint {
    /// An endpoint on the open channel `channel`. `first_control_message` is
    /// this end's capabilities ([`crate::peer::Peer::capabilities_message`]):
    /// it goes first, on the control stream.
    pub fn new(
        channel: ChannelId,
        transport: Transport,
        config: EndpointConfig,
        first_control_message: Vec<u8>,
    ) -> Result<Self, EndpointError> {
        if transport.is_failed() {
            return Err(ChannelError::Failed.into());
        }
        let mux = Mux::new(first_control_message, config.mux)?;
        Ok(Self {
            config,
            mux,
            current: Slot { channel, transport },
            switch: Switch::Idle,
            class_streams: [Some(StreamId::CONTROL), None, None, None],
            events: VecDeque::new(),
            next_tick_ms: 0,
            failed: false,
        })
    }

    /// The channel this end sends on.
    pub fn channel(&self) -> ChannelId {
        self.current.channel
    }

    /// Every channel this endpoint holds: the current one, and during a
    /// switch the old or the new one. To end the conversation, close them
    /// all.
    pub fn channels(&self) -> Vec<ChannelId> {
        let mut channels = vec![self.current.channel];
        match &self.switch {
            Switch::Ready(slot) | Switch::Sent(slot) | Switch::Answer(slot) => {
                channels.push(slot.channel)
            }
            Switch::Idle | Switch::Requested(_) => {}
        }
        channels
    }

    /// The current channel's open transport.
    pub fn transport(&self) -> &Transport {
        &self.current.transport
    }

    /// The streams, for opening streams of the caller's own.
    pub fn mux(&self) -> &Mux {
        &self.mux
    }

    /// The streams, for opening streams of the caller's own.
    pub fn mux_mut(&mut self) -> &mut Mux {
        &mut self.mux
    }

    /// Whether the endpoint failed. The caller closes its channels.
    pub fn is_failed(&self) -> bool {
        self.failed
    }

    /// When the next tick is due, on the caller's clock.
    pub fn next_tick_ms(&self) -> u64 {
        self.next_tick_ms
    }

    /// Whether, at `now_ms`, the desktop should open a new channel to
    /// replace the current one. Always false at the host, which answers
    /// switches and never starts them.
    pub fn rehandshake_due(&self, now_ms: u64) -> bool {
        matches!(self.switch, Switch::Idle)
            && self.current.transport.is_initiator()
            && self.current.transport.rehandshake_due(now_ms)
    }

    /// Hands over the new channel `channel`, opened with a full bootstrap
    /// and handshake beside the current one.
    ///
    /// - The desktop calls it when its re-handshake finishes; the switch
    ///   frame goes on the next tick.
    /// - The host calls it on [`EndpointEvent::SwitchRequested`], with the
    ///   channel whose handshake hash the event names.
    ///
    /// The new channel must reach the same static key, in the same role,
    /// with the same protocol version.
    pub fn switch_to(
        &mut self,
        channel: ChannelId,
        transport: Transport,
    ) -> Result<(), EndpointError> {
        if self.failed {
            return Err(EndpointError::Failed);
        }
        if transport.is_failed() {
            return Err(ChannelError::Failed.into());
        }
        let current = &self.current.transport;
        if channel == self.current.channel {
            return Err(EndpointError::Switch(
                "the new channel has the current one's ID",
            ));
        }
        if transport.remote_static() != current.remote_static() {
            return Err(EndpointError::Switch("the new channel reaches another key"));
        }
        if transport.is_initiator() != current.is_initiator() {
            return Err(EndpointError::Switch("the new channel has the other role"));
        }
        if transport.version() != current.version() {
            return Err(EndpointError::Switch(
                "the new channel runs another version",
            ));
        }
        let slot = Slot { channel, transport };
        self.switch = match &self.switch {
            Switch::Idle if slot.transport.is_initiator() => Switch::Ready(slot),
            Switch::Requested(hash) if !slot.transport.is_initiator() => {
                if slot.transport.handshake_hash() != hash {
                    return Err(EndpointError::Switch(
                        "the new channel isn't the one the other end named",
                    ));
                }
                Switch::Answer(slot)
            }
            _ => return Err(EndpointError::Switch("no switch can start now")),
        };
        Ok(())
    }

    /// Queues a schema message in `class`, on the endpoint's stream for that
    /// class, with the trace ID that follows it. Messages of one class keep
    /// their order. Returns the stream.
    pub fn send(
        &mut self,
        class: Class,
        message: Vec<u8>,
        trace: Option<TraceId>,
    ) -> Result<StreamId, EndpointError> {
        if self.failed {
            return Err(EndpointError::Failed);
        }
        let stream = match self.class_streams[class.index()] {
            Some(stream) => stream,
            None => {
                let stream = self.mux.open(class)?;
                self.class_streams[class.index()] = Some(stream);
                stream
            }
        };
        self.mux.send(stream, message, trace)?;
        Ok(stream)
    }

    /// The tick: at or after [`Endpoint::next_tick_ms`], builds up to `room`
    /// records from what is queued and returns them in order. Earlier, it
    /// returns nothing. Give `room` from the link
    /// ([`crate::link::Link::window_room`]), so records don't wait in the
    /// link's queue where nothing can overtake them.
    pub fn tick(&mut self, now_ms: u64, room: usize) -> Result<Vec<OutRecord>, EndpointError> {
        if self.failed {
            return Err(EndpointError::Failed);
        }
        if now_ms < self.next_tick_ms {
            return Ok(Vec::new());
        }
        let tick = self.config.tick_ms;
        if let Some(ticks) = now_ms.checked_div(tick) {
            self.next_tick_ms = ticks.saturating_add(1).saturating_mul(tick);
        }
        let result = self.build_records(room);
        if result.is_err() {
            self.failed = true;
        }
        result
    }

    /// Takes a channel message the link delivered on `channel`.
    pub fn receive(&mut self, channel: ChannelId, message: &[u8]) -> Result<(), EndpointError> {
        if self.failed {
            return Err(EndpointError::Failed);
        }
        let result = self.receive_record(channel, message);
        if result.is_err() {
            self.failed = true;
        }
        result
    }

    /// The next event.
    pub fn poll_event(&mut self) -> Option<EndpointEvent> {
        self.events
            .pop_front()
            .or_else(|| self.mux.poll_event().map(EndpointEvent::Stream))
    }

    fn build_records(&mut self, room: usize) -> Result<Vec<OutRecord>, EndpointError> {
        let mut out = Vec::new();
        while out.len() < room {
            let switch_hash = match &self.switch {
                Switch::Ready(next) | Switch::Answer(next) => {
                    Some(*next.transport.handshake_hash())
                }
                _ => None,
            };
            let Some(Built {
                content,
                trace,
                switched,
            }) = self.mux.build(MAX_CONTENT_LEN, switch_hash.as_ref())?
            else {
                break;
            };
            let data = self.config.padding.pad(&content);
            let message = self.current.transport.seal(&data)?;
            out.push(OutRecord {
                channel: self.current.channel,
                message,
                trace,
            });
            if switched {
                self.finish_switch_out();
            }
        }
        Ok(out)
    }

    /// The switch frame went out on the current channel: move to the new
    /// one.
    fn finish_switch_out(&mut self) {
        match std::mem::replace(&mut self.switch, Switch::Idle) {
            Switch::Ready(next) => {
                let old = std::mem::replace(&mut self.current, next);
                self.switch = Switch::Sent(old);
            }
            Switch::Answer(next) => {
                let old = std::mem::replace(&mut self.current, next);
                self.events.push_back(EndpointEvent::Retired {
                    channel: old.channel,
                });
            }
            other => self.switch = other,
        }
    }

    fn receive_record(&mut self, channel: ChannelId, message: &[u8]) -> Result<(), EndpointError> {
        if MessageType::of(message) != Some(MessageType::Record) {
            return Err(EndpointError::NotARecord);
        }
        let source = match &self.switch {
            Switch::Idle | Switch::Ready(_) if channel == self.current.channel => Source::Current,
            Switch::Sent(old) if channel == old.channel => Source::Old,
            Switch::Sent(_) if channel == self.current.channel => {
                return Err(EndpointError::Switch(
                    "a record on the new channel before the other end switched",
                ))
            }
            Switch::Requested(_) => {
                return Err(EndpointError::Switch(
                    "a record before the switch was answered",
                ))
            }
            Switch::Answer(next) if channel == next.channel => Source::Next,
            Switch::Answer(_) if channel == self.current.channel => {
                return Err(EndpointError::Switch(
                    "a record on the channel the other end left",
                ))
            }
            _ => return Err(EndpointError::UnknownChannel(channel)),
        };
        let transport = match (source, &mut self.switch) {
            (Source::Current, _) => &mut self.current.transport,
            (Source::Old, Switch::Sent(old)) => &mut old.transport,
            (Source::Next, Switch::Answer(next)) => &mut next.transport,
            _ => return Err(EndpointError::UnknownChannel(channel)),
        };
        let data = transport.open(message)?;
        let content = unpad(&data)?;
        if let Some(hash) = self.mux.receive(content)? {
            self.on_switch(source, hash)?;
        }
        Ok(())
    }

    fn on_switch(&mut self, source: Source, hash: [u8; 32]) -> Result<(), EndpointError> {
        match (&self.switch, source) {
            (Switch::Sent(_), Source::Old) => {
                if hash != *self.current.transport.handshake_hash() {
                    return Err(EndpointError::Switch(
                        "the other end switched to another channel",
                    ));
                }
                if let Switch::Sent(old) = std::mem::replace(&mut self.switch, Switch::Idle) {
                    self.events.push_back(EndpointEvent::Retired {
                        channel: old.channel,
                    });
                }
                Ok(())
            }
            (Switch::Idle, Source::Current) if !self.current.transport.is_initiator() => {
                self.switch = Switch::Requested(hash);
                self.events.push_back(EndpointEvent::SwitchRequested {
                    handshake_hash: hash,
                });
                Ok(())
            }
            _ => Err(EndpointError::Switch("a switch this end didn't expect")),
        }
    }
}
