//! An in-memory transport for tests: two one-way pipes that lose, repeat,
//! reorder and stall frames.
//!
//! Every choice comes from a generator seeded by the caller, and time is the
//! caller's clock, so a run with the same seed, faults and calls is repeated
//! exactly. The transport sits under the link layer ([`crate::link::Link`]),
//! which must turn whatever it does into ordered, exactly-once delivery or a
//! reset; the channel above must never see the damage.

use std::cmp::Reverse;
use std::collections::BinaryHeap;

/// What a pipe does to the frames it carries. Probabilities are from 0 to 1.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Faults {
    /// The chance that a frame is lost.
    pub loss: f64,
    /// The chance that a frame arrives twice.
    pub duplicate: f64,
    /// The chance that a frame is held back by up to `reorder_ms` more, so
    /// later frames overtake it.
    pub reorder: f64,
    pub reorder_ms: u64,
    /// The delay of every frame.
    pub delay_ms: u64,
    /// The chance, on each send, that the pipe stops delivering for
    /// `stall_ms`. Frames sent meanwhile wait, then arrive together.
    pub stall: f64,
    pub stall_ms: u64,
    /// The most frames in the pipe at once; a frame sent beyond it is lost.
    pub capacity: usize,
}

impl Faults {
    /// A pipe that delivers every frame once, in order, after `delay_ms`.
    pub const fn none(delay_ms: u64) -> Self {
        Self {
            loss: 0.0,
            duplicate: 0.0,
            reorder: 0.0,
            reorder_ms: 0,
            delay_ms,
            stall: 0.0,
            stall_ms: 0,
            capacity: usize::MAX,
        }
    }

    /// A rough pipe: 5 % loss, 2 % duplicates, 10 % reordered by up to
    /// 50 ms, a 10 ms delay, and a 200 ms stall on 0.5 % of sends.
    pub const fn rough() -> Self {
        Self {
            loss: 0.05,
            duplicate: 0.02,
            reorder: 0.10,
            reorder_ms: 50,
            delay_ms: 10,
            stall: 0.005,
            stall_ms: 200,
            capacity: 4096,
        }
    }
}

/// How many frames a pipe lost, repeated, held back and delivered.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PipeStats {
    pub sent: u64,
    pub lost: u64,
    pub duplicated: u64,
    pub reordered: u64,
    pub stalls: u64,
    pub delivered: u64,
}

/// SplitMix64: small, fast, and the same on every platform.
#[derive(Debug, Clone)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(seed)
    }

    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// A number from 0 (included) to 1 (excluded).
    pub fn next_f64(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }

    /// Whether an event of probability `p` happens.
    pub fn chance(&mut self, p: f64) -> bool {
        p > 0.0 && self.next_f64() < p
    }

    /// A number from 0 to `max`, both included.
    pub fn up_to(&mut self, max: u64) -> u64 {
        match max.checked_add(1) {
            Some(bound) => self.next_u64() % bound,
            None => self.next_u64(),
        }
    }
}

/// One direction of the transport.
#[derive(Debug)]
pub struct Pipe {
    rng: Rng,
    faults: Faults,
    /// Frames in flight by delivery time, then by the order they were sent.
    in_flight: BinaryHeap<Reverse<(u64, u64, Vec<u8>)>>,
    order: u64,
    stalled_until: u64,
    stats: PipeStats,
}

impl Pipe {
    /// A pipe whose choices follow `seed`.
    pub fn new(seed: u64, faults: Faults) -> Self {
        Self {
            rng: Rng::new(seed),
            faults,
            in_flight: BinaryHeap::new(),
            order: 0,
            stalled_until: 0,
            stats: PipeStats::default(),
        }
    }

    /// Changes the faults from now on.
    pub fn set_faults(&mut self, faults: Faults) {
        self.faults = faults;
    }

    /// Stops delivery until `until_ms`.
    pub fn stall_until(&mut self, until_ms: u64) {
        self.stalled_until = self.stalled_until.max(until_ms);
        self.stats.stalls += 1;
    }

    /// Puts a frame in the pipe at `now_ms`.
    pub fn send(&mut self, frame: Vec<u8>, now_ms: u64) {
        self.stats.sent += 1;
        if self.rng.chance(self.faults.stall) && self.stalled_until <= now_ms {
            self.stall_until(now_ms.saturating_add(self.faults.stall_ms));
        }
        if self.rng.chance(self.faults.loss) {
            self.stats.lost += 1;
            return;
        }
        if self.rng.chance(self.faults.duplicate) {
            self.stats.duplicated += 1;
            self.enqueue(frame.clone(), now_ms);
        }
        self.enqueue(frame, now_ms);
    }

    fn enqueue(&mut self, frame: Vec<u8>, now_ms: u64) {
        if self.in_flight.len() >= self.faults.capacity {
            self.stats.lost += 1;
            return;
        }
        let mut at = now_ms.saturating_add(self.faults.delay_ms);
        if self.rng.chance(self.faults.reorder) {
            self.stats.reordered += 1;
            at = at.saturating_add(1 + self.rng.up_to(self.faults.reorder_ms));
        }
        self.order += 1;
        self.in_flight.push(Reverse((at, self.order, frame)));
    }

    /// The next frame due at `now_ms`, if any.
    pub fn recv(&mut self, now_ms: u64) -> Option<Vec<u8>> {
        if now_ms < self.stalled_until {
            return None;
        }
        let Reverse((at, _, _)) = self.in_flight.peek()?;
        if *at > now_ms {
            return None;
        }
        let Reverse((_, _, frame)) = self.in_flight.pop()?;
        self.stats.delivered += 1;
        Some(frame)
    }

    /// When the next frame becomes due, stalls included.
    pub fn next_delivery_ms(&self) -> Option<u64> {
        let Reverse((at, _, _)) = self.in_flight.peek()?;
        Some((*at).max(self.stalled_until))
    }

    /// How many frames are in the pipe.
    pub fn in_flight(&self) -> usize {
        self.in_flight.len()
    }

    pub fn stats(&self) -> PipeStats {
        self.stats
    }
}

/// The two sides of an in-memory transport.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Side {
    A,
    B,
}

impl Side {
    /// The other side.
    pub fn other(self) -> Self {
        match self {
            Self::A => Self::B,
            Self::B => Self::A,
        }
    }
}

/// A transport between two sides, one pipe each way.
#[derive(Debug)]
pub struct MemoryTransport {
    a_to_b: Pipe,
    b_to_a: Pipe,
}

impl MemoryTransport {
    /// A transport with the same faults both ways. Each pipe gets its own
    /// generator, both derived from `seed`.
    pub fn new(seed: u64, faults: Faults) -> Self {
        let mut seeds = Rng::new(seed);
        Self {
            a_to_b: Pipe::new(seeds.next_u64(), faults),
            b_to_a: Pipe::new(seeds.next_u64(), faults),
        }
    }

    /// The pipe that carries what `from` sends.
    pub fn pipe_mut(&mut self, from: Side) -> &mut Pipe {
        match from {
            Side::A => &mut self.a_to_b,
            Side::B => &mut self.b_to_a,
        }
    }

    /// The pipe that carries what `from` sends.
    pub fn pipe(&self, from: Side) -> &Pipe {
        match from {
            Side::A => &self.a_to_b,
            Side::B => &self.b_to_a,
        }
    }

    /// `from` sends a frame at `now_ms`.
    pub fn send(&mut self, from: Side, frame: Vec<u8>, now_ms: u64) {
        self.pipe_mut(from).send(frame, now_ms);
    }

    /// The next frame for `to` due at `now_ms`.
    pub fn recv(&mut self, to: Side, now_ms: u64) -> Option<Vec<u8>> {
        self.pipe_mut(to.other()).recv(now_ms)
    }

    /// When the next frame becomes due, either way.
    pub fn next_delivery_ms(&self) -> Option<u64> {
        match (
            self.a_to_b.next_delivery_ms(),
            self.b_to_a.next_delivery_ms(),
        ) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }
}
