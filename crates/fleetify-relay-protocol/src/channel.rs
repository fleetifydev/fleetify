//! The end-to-end channel: the bootstrap, a Noise IK handshake bound to it,
//! and the transport that seals and opens records.
//!
//! The initiator knows the responder's static key before it starts (IK), so
//! the responder is authenticated by the first message; the initiator's
//! static key reaches the responder encrypted in that message, and the
//! responder decides whether to accept it ([`PendingInitiator`]).
//!
//! Every value that crosses the wire is a *channel message*: one type byte,
//! then a body. The link layer below carries each one whole, in order; the
//! relay forwards them and can read only the bootstrap.
//!
//! | Type   | Message                                  | Sent by   |
//! |--------|------------------------------------------|-----------|
//! | `0x01` | bootstrap [`Hello`] (frozen)             | initiator |
//! | `0x02` | bootstrap [`Reply`] (frozen)             | responder |
//! | `0x03` | Noise handshake message 1                | initiator |
//! | `0x04` | Noise handshake message 2                | responder |
//! | `0x05` | transport record                         | both      |
//!
//! The order is fixed: Hello, Reply, message 1, message 2, then records in
//! both directions. Neither handshake message carries application data.
//!
//! Nothing here touches a clock, a socket or a task: the caller moves the
//! bytes and says what time it is.

use std::fmt;

use snow::params::{DHChoice, NoiseParams};
use snow::resolvers::{CryptoResolver, DefaultResolver};
use zeroize::{Zeroize, Zeroizing};

use crate::bootstrap::{BootstrapError, Hello, Id, Reply, ReplyStatus, TYPE_HELLO, TYPE_REPLY};
use crate::version::{select, ProtocolVersion, VersionPolicy, NOISE_SUITE_V1};

/// The type byte of the initiator's Noise handshake message.
pub const TYPE_HANDSHAKE_1: u8 = 0x03;

/// The type byte of the responder's Noise handshake message.
pub const TYPE_HANDSHAKE_2: u8 = 0x04;

/// The type byte of a transport record.
pub const TYPE_RECORD: u8 = 0x05;

/// The length of a Curve25519 key, private or public.
pub const KEY_LEN: usize = 32;

/// The longest Noise message, ciphertext and tag together.
pub const MAX_NOISE_MESSAGE_LEN: usize = 65_535;

/// The length of a ChaChaPoly authentication tag.
pub const TAG_LEN: usize = 16;

/// The most data one record carries: a Noise message less its tag and the
/// record's flags byte. Anything longer is fragmented above this layer.
pub const MAX_RECORD_DATA: usize = MAX_NOISE_MESSAGE_LEN - TAG_LEN - 1;

/// The flags bit that says the sender moves its sending key forward after
/// this record (Noise `REKEY`). Every other bit is reserved and must be 0.
pub const RECORD_FLAG_KEY_UPDATE: u8 = 0x01;

/// The label at the start of the prologue.
pub const PROLOGUE_LABEL: &[u8] = b"fleetify-relay-prologue";

/// Room for a handshake message of the version 1 suite with an empty payload:
/// message 1 is 96 bytes, message 2 is 48.
const HANDSHAKE_BUF_LEN: usize = 256;

/// The kind of a channel message, from its type byte.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MessageType {
    Hello,
    Reply,
    Handshake1,
    Handshake2,
    Record,
}

impl MessageType {
    /// The kind of `message`, or `None` for an empty message or a type byte
    /// no version defines.
    pub fn of(message: &[u8]) -> Option<Self> {
        match *message.first()? {
            TYPE_HELLO => Some(Self::Hello),
            TYPE_REPLY => Some(Self::Reply),
            TYPE_HANDSHAKE_1 => Some(Self::Handshake1),
            TYPE_HANDSHAKE_2 => Some(Self::Handshake2),
            TYPE_RECORD => Some(Self::Record),
            _ => None,
        }
    }
}

/// Why the channel failed. Every error but [`ChannelError::Refused`] leaves
/// nothing to continue: the caller drops the channel and, to try again, starts
/// a new one from the bootstrap.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ChannelError {
    #[error("bootstrap: {0}")]
    Bootstrap(#[from] BootstrapError),
    #[error("the responder refused the channel ({status:?})")]
    Refused {
        status: ReplyStatus,
        /// The responder's minimum version, so the caller can say which end
        /// needs updating. The relay can forge a refusal, so this is advice,
        /// never a reason to offer less.
        responder_min: u16,
        /// The versions the responder speaks.
        responder_offers: Vec<u16>,
    },
    #[error("the bootstrap reply chose version {chosen}, not the one both ends agree on")]
    Downgrade { chosen: u16 },
    #[error("{0} has no channel in this build")]
    UnsupportedVersion(ProtocolVersion),
    #[error("an empty channel message")]
    EmptyMessage,
    #[error("expected a channel message of type {expected:#04x}, got {found:#04x}")]
    UnexpectedMessage { expected: u8, found: u8 },
    #[error("a handshake message carried application data")]
    HandshakePayload,
    #[error("the handshake failed: a wrong key, or a bootstrap changed on the way")]
    HandshakeFailed,
    #[error("a record of {len} bytes is above the limit of {max}")]
    RecordTooLarge { len: usize, max: usize },
    #[error("a record is shorter than its tag and flags")]
    RecordTooShort,
    #[error("a record failed to decrypt: lost, repeated, reordered or changed on the way")]
    Decrypt,
    #[error("a record carries flag bits {0:#04x}, which this version doesn't know")]
    UnknownRecordFlags(u8),
    #[error("the channel failed earlier and can't be used")]
    Failed,
    #[error("the key pair could not be made")]
    Key,
    #[error("the Noise layer failed")]
    Noise(#[source] snow::Error),
}

/// A static public key.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct PublicKey([u8; KEY_LEN]);

impl PublicKey {
    /// The key made of `bytes`.
    pub const fn from_bytes(bytes: [u8; KEY_LEN]) -> Self {
        Self(bytes)
    }

    /// The key's bytes.
    pub fn as_bytes(&self) -> &[u8; KEY_LEN] {
        &self.0
    }

    fn from_slice(bytes: &[u8]) -> Option<Self> {
        bytes.try_into().ok().map(Self)
    }
}

impl fmt::Debug for PublicKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("PublicKey(")?;
        for byte in &self.0 {
            write!(f, "{byte:02x}")?;
        }
        f.write_str(")")
    }
}

/// A static Curve25519 key pair. The private half is wiped when the pair is
/// dropped, and `Debug` never shows it.
#[derive(Clone)]
pub struct StaticKeypair {
    private: Zeroizing<[u8; KEY_LEN]>,
    public: PublicKey,
}

impl StaticKeypair {
    /// A new key pair from the operating system's random source.
    pub fn generate() -> Result<Self, ChannelError> {
        let mut pair = builder(ProtocolVersion::V1)?
            .generate_keypair()
            .map_err(ChannelError::Noise)?;
        let private: Option<[u8; KEY_LEN]> = pair.private.as_slice().try_into().ok();
        pair.private.zeroize();
        let (Some(private), Some(public)) = (private, PublicKey::from_slice(&pair.public)) else {
            return Err(ChannelError::Key);
        };
        Ok(Self {
            private: Zeroizing::new(private),
            public,
        })
    }

    /// The key pair whose private half is `private`.
    pub fn from_private(private: [u8; KEY_LEN]) -> Result<Self, ChannelError> {
        let private = Zeroizing::new(private);
        let mut dh = DefaultResolver
            .resolve_dh(&DHChoice::Curve25519)
            .ok_or(ChannelError::Key)?;
        dh.set(&private[..]);
        let public = PublicKey::from_slice(dh.pubkey()).ok_or(ChannelError::Key)?;
        Ok(Self { private, public })
    }

    /// The public half.
    pub fn public(&self) -> &PublicKey {
        &self.public
    }

    /// The private half, for the caller to store. Keep it out of logs.
    pub fn private_bytes(&self) -> &[u8; KEY_LEN] {
        &self.private
    }
}

impl fmt::Debug for StaticKeypair {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StaticKeypair")
            .field("public", &self.public)
            .field("private", &"<redacted>")
            .finish()
    }
}

/// When a channel's keys move on. Both limits are the caller's to choose;
/// the defaults suit a long-lived interactive channel.
///
/// - A **key update** is in-band and cheap: a record carrying
///   [`RECORD_FLAG_KEY_UPDATE`] tells the receiver that the sender's key moves
///   forward (Noise `REKEY`) after it. [`Transport::seal`] sends one by itself
///   once enough records or bytes went out under one key, and the caller can
///   ask for one at any time ([`Transport::request_key_update`]).
/// - A **re-handshake** runs the whole bootstrap and handshake again, with
///   fresh ephemeral keys. It happens on every reconnect, since a transport is
///   never carried over to a new connection, and when
///   [`Transport::rehandshake_due`] says the channel is old enough. The
///   caller drives that clock.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RekeyPolicy {
    /// After this many records sent under one key, the next record carries a
    /// key update.
    pub update_after_records: u64,
    /// After this many bytes of record data sent under one key, the next
    /// record carries a key update.
    pub update_after_bytes: u64,
    /// After this many milliseconds since the handshake,
    /// [`Transport::rehandshake_due`] turns true.
    pub rehandshake_after_ms: u64,
}

impl Default for RekeyPolicy {
    fn default() -> Self {
        Self {
            update_after_records: 1 << 16,
            update_after_bytes: 1 << 28,
            rehandshake_after_ms: 60 * 60 * 1000,
        }
    }
}

/// The Noise prologue of a channel whose bootstrap was `hello` and then
/// `reply`, each exactly as it crossed the wire:
///
/// ```text
/// PROLOGUE_LABEL || u16be(len(hello)) || hello || u16be(len(reply)) || reply
/// ```
///
/// Both ends build it from the bytes they saw. The Hello carries the
/// initiator's version offers and minimum, the organisation ID and the host
/// ID; the Reply carries the chosen version and the responder's offers and
/// minimum. If the relay changed a single byte of either, the two prologues
/// differ and the first handshake message fails to authenticate.
pub fn prologue(hello: &[u8], reply: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(PROLOGUE_LABEL.len() + 4 + hello.len() + reply.len());
    out.extend_from_slice(PROLOGUE_LABEL);
    // A bootstrap message is at most a few kilobytes (MAX_OFFERS, MAX_ID_LEN,
    // MAX_EXT_LEN), so its length fits 16 bits.
    out.extend_from_slice(&(hello.len() as u16).to_be_bytes());
    out.extend_from_slice(hello);
    out.extend_from_slice(&(reply.len() as u16).to_be_bytes());
    out.extend_from_slice(reply);
    out
}

/// What the initiator needs to open a channel.
#[derive(Debug, Clone)]
pub struct InitiatorConfig {
    /// The initiator's static key pair.
    pub local: StaticKeypair,
    /// The responder's static public key, known before the channel opens.
    pub remote: PublicKey,
    /// The organisation the responder belongs to.
    pub org_id: Id,
    /// The host the initiator wants to reach.
    pub host_id: Id,
    pub versions: VersionPolicy,
    pub rekey: RekeyPolicy,
}

/// An initiator that has sent its Hello and waits for the Reply.
pub struct Initiator {
    config: InitiatorConfig,
    hello: Vec<u8>,
}

impl Initiator {
    /// Starts a channel: returns the initiator and the Hello to send.
    pub fn start(config: InitiatorConfig) -> Result<(Self, Vec<u8>), ChannelError> {
        let hello = Hello {
            min_version: config.versions.minimum().get(),
            offers: config.versions.offer_numbers(),
            org_id: config.org_id.clone(),
            host_id: config.host_id.clone(),
            ext: Vec::new(),
        }
        .encode()?;
        let initiator = Self {
            config,
            hello: hello.clone(),
        };
        Ok((initiator, hello))
    }

    /// Takes the responder's Reply. On acceptance, checks that the version
    /// chosen is the one both policies lead to, and returns the handshake in
    /// progress and its first message to send.
    pub fn read_reply(
        self,
        reply_bytes: &[u8],
    ) -> Result<(InitiatorHandshake, Vec<u8>), ChannelError> {
        let reply = Reply::decode(reply_bytes)?;
        if reply.status != ReplyStatus::Accepted {
            return Err(ChannelError::Refused {
                status: reply.status,
                responder_min: reply.min_version,
                responder_offers: reply.offers,
            });
        }
        let ours = &self.config.versions;
        let agreed = select(
            &ours.offer_numbers(),
            ours.minimum().get(),
            &reply.offers,
            reply.min_version,
        );
        let version = match agreed {
            Some(version) if version.get() == reply.chosen => version,
            _ => {
                return Err(ChannelError::Downgrade {
                    chosen: reply.chosen,
                })
            }
        };
        let prologue = prologue(&self.hello, reply_bytes);
        let mut handshake = builder(version)?
            .local_private_key(self.config.local.private_bytes())
            .and_then(|b| b.remote_public_key(self.config.remote.as_bytes()))
            .and_then(|b| b.prologue(&prologue))
            .and_then(|b| b.build_initiator())
            .map(Box::new)
            .map_err(ChannelError::Noise)?;
        let message = write_handshake(&mut handshake, TYPE_HANDSHAKE_1)?;
        Ok((
            InitiatorHandshake {
                handshake,
                version,
                remote: self.config.remote,
                rekey: self.config.rekey,
            },
            message,
        ))
    }
}

impl fmt::Debug for Initiator {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Initiator")
            .field("config", &self.config)
            .finish_non_exhaustive()
    }
}

/// An initiator that has sent handshake message 1 and waits for message 2.
pub struct InitiatorHandshake {
    handshake: Box<snow::HandshakeState>,
    version: ProtocolVersion,
    remote: PublicKey,
    rekey: RekeyPolicy,
}

impl InitiatorHandshake {
    /// The version the channel runs.
    pub fn version(&self) -> ProtocolVersion {
        self.version
    }

    /// Takes handshake message 2 and returns the open channel, established
    /// at `now_ms` on the caller's clock.
    pub fn read_response(mut self, message: &[u8], now_ms: u64) -> Result<Transport, ChannelError> {
        read_handshake(&mut self.handshake, message, TYPE_HANDSHAKE_2)?;
        Transport::new(
            self.handshake,
            self.version,
            self.remote,
            self.rekey,
            now_ms,
        )
    }
}

impl fmt::Debug for InitiatorHandshake {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("InitiatorHandshake")
            .field("version", &self.version)
            .field("remote", &self.remote)
            .finish_non_exhaustive()
    }
}

/// What the responder needs to answer channels.
#[derive(Debug, Clone)]
pub struct ResponderConfig {
    /// The responder's static key pair, whose public half the initiators know.
    pub local: StaticKeypair,
    /// The responder's organisation.
    pub org_id: Id,
    /// The responder's own host ID.
    pub host_id: Id,
    pub versions: VersionPolicy,
    pub rekey: RekeyPolicy,
}

/// What the responder made of a Hello.
#[derive(Debug)]
pub enum HelloOutcome {
    /// Send `reply`, then give the initiator's handshake message to
    /// `handshake`.
    Accepted {
        reply: Vec<u8>,
        handshake: ResponderHandshake,
    },
    /// Send `reply`, then close: there is no channel.
    Refused { reply: Vec<u8>, status: ReplyStatus },
}

/// Answers a Hello. A Hello that breaks the frozen layout is an error and gets
/// no reply; one that asks for another host, or shares no version with this
/// responder, gets a refusal that names the responder's versions.
pub fn respond(config: &ResponderConfig, hello_bytes: &[u8]) -> Result<HelloOutcome, ChannelError> {
    let hello = Hello::decode(hello_bytes)?;
    let ours = config.versions.offer_numbers();
    let our_min = config.versions.minimum().get();
    let outcome = if hello.org_id != config.org_id || hello.host_id != config.host_id {
        Err(ReplyStatus::WrongHost)
    } else if let Some(version) = select(&hello.offers, hello.min_version, &ours, our_min) {
        Ok(version)
    } else if hello.offers.last().is_some_and(|&v| v < our_min) {
        Err(ReplyStatus::InitiatorTooOld)
    } else if ours.last().is_some_and(|&v| v < hello.min_version) {
        Err(ReplyStatus::ResponderTooOld)
    } else {
        Err(ReplyStatus::NoCommonVersion)
    };
    let (status, chosen) = match outcome {
        Ok(version) => (ReplyStatus::Accepted, version.get()),
        Err(status) => (status, 0),
    };
    let reply = Reply {
        status,
        chosen,
        min_version: our_min,
        offers: ours,
        ext: Vec::new(),
    }
    .encode()?;
    let Ok(version) = outcome else {
        return Ok(HelloOutcome::Refused { reply, status });
    };
    let prologue = prologue(hello_bytes, &reply);
    let handshake = builder(version)?
        .local_private_key(config.local.private_bytes())
        .and_then(|b| b.prologue(&prologue))
        .and_then(|b| b.build_responder())
        .map(Box::new)
        .map_err(ChannelError::Noise)?;
    Ok(HelloOutcome::Accepted {
        reply,
        handshake: ResponderHandshake {
            handshake,
            version,
            rekey: config.rekey,
        },
    })
}

/// A responder that has sent an accepting Reply and waits for handshake
/// message 1.
pub struct ResponderHandshake {
    handshake: Box<snow::HandshakeState>,
    version: ProtocolVersion,
    rekey: RekeyPolicy,
}

impl ResponderHandshake {
    /// The version the channel runs.
    pub fn version(&self) -> ProtocolVersion {
        self.version
    }

    /// Takes handshake message 1. It authenticates the responder's own key and
    /// both bootstrap messages, and reveals the initiator's static key, which
    /// the caller checks before accepting.
    pub fn read_initiation(mut self, message: &[u8]) -> Result<PendingInitiator, ChannelError> {
        read_handshake(&mut self.handshake, message, TYPE_HANDSHAKE_1)?;
        let remote = self
            .handshake
            .get_remote_static()
            .and_then(PublicKey::from_slice)
            .ok_or(ChannelError::HandshakeFailed)?;
        Ok(PendingInitiator {
            handshake: self.handshake,
            version: self.version,
            remote,
            rekey: self.rekey,
        })
    }
}

impl fmt::Debug for ResponderHandshake {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ResponderHandshake")
            .field("version", &self.version)
            .finish_non_exhaustive()
    }
}

/// An initiator whose handshake message 1 checked out, waiting for the
/// responder's decision. To refuse it, drop it and close.
pub struct PendingInitiator {
    handshake: Box<snow::HandshakeState>,
    version: ProtocolVersion,
    remote: PublicKey,
    rekey: RekeyPolicy,
}

impl PendingInitiator {
    /// The initiator's static key, proven by the handshake. The caller
    /// accepts only a key it knows, and checks that it is the key of the
    /// device the relay says the message came from.
    pub fn remote_static(&self) -> &PublicKey {
        &self.remote
    }

    /// The version the channel runs.
    pub fn version(&self) -> ProtocolVersion {
        self.version
    }

    /// Accepts the initiator: returns the open channel, established at
    /// `now_ms` on the caller's clock, and handshake message 2 to send.
    pub fn accept(mut self, now_ms: u64) -> Result<(Transport, Vec<u8>), ChannelError> {
        let message = write_handshake(&mut self.handshake, TYPE_HANDSHAKE_2)?;
        let transport = Transport::new(
            self.handshake,
            self.version,
            self.remote,
            self.rekey,
            now_ms,
        )?;
        Ok((transport, message))
    }
}

impl fmt::Debug for PendingInitiator {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PendingInitiator")
            .field("version", &self.version)
            .field("remote", &self.remote)
            .finish_non_exhaustive()
    }
}

/// An open channel: seals and opens records, in order.
///
/// Records use Noise's implicit nonces, so each one must arrive exactly once
/// and in the order it was sealed; the link layer below guarantees that. A
/// record that fails to open, or any other error, leaves the transport
/// failed, and every later call returns [`ChannelError::Failed`].
pub struct Transport {
    state: snow::TransportState,
    version: ProtocolVersion,
    remote: PublicKey,
    handshake_hash: [u8; 32],
    rekey: RekeyPolicy,
    established_at_ms: u64,
    records_since_update: u64,
    bytes_since_update: u64,
    update_requested: bool,
    failed: bool,
}

impl Transport {
    fn new(
        handshake: Box<snow::HandshakeState>,
        version: ProtocolVersion,
        remote: PublicKey,
        rekey: RekeyPolicy,
        now_ms: u64,
    ) -> Result<Self, ChannelError> {
        let handshake_hash: [u8; 32] = handshake
            .get_handshake_hash()
            .try_into()
            .map_err(|_| ChannelError::HandshakeFailed)?;
        let state = (*handshake)
            .into_transport_mode()
            .map_err(ChannelError::Noise)?;
        Ok(Self {
            state,
            version,
            remote,
            handshake_hash,
            rekey,
            established_at_ms: now_ms,
            records_since_update: 0,
            bytes_since_update: 0,
            update_requested: false,
            failed: false,
        })
    }

    /// The version the channel runs.
    pub fn version(&self) -> ProtocolVersion {
        self.version
    }

    /// The other end's static key.
    pub fn remote_static(&self) -> &PublicKey {
        &self.remote
    }

    /// The Noise handshake hash: the same at both ends and unique to this
    /// channel, for binding things above the channel to it.
    pub fn handshake_hash(&self) -> &[u8; 32] {
        &self.handshake_hash
    }

    /// Whether this end started the channel.
    pub fn is_initiator(&self) -> bool {
        self.state.is_initiator()
    }

    /// When the handshake finished, on the caller's clock.
    pub fn established_at_ms(&self) -> u64 {
        self.established_at_ms
    }

    /// Whether the transport failed and can no longer be used.
    pub fn is_failed(&self) -> bool {
        self.failed
    }

    /// Whether the channel is old enough, at `now_ms`, to be replaced by a
    /// new handshake. The caller then opens a new channel and retires this
    /// one once its traffic has moved.
    pub fn rehandshake_due(&self, now_ms: u64) -> bool {
        now_ms.saturating_sub(self.established_at_ms) >= self.rekey.rehandshake_after_ms
    }

    /// Makes the next sealed record carry a key update.
    pub fn request_key_update(&mut self) {
        self.update_requested = true;
    }

    /// Seals `data` (at most [`MAX_RECORD_DATA`] bytes) into a record: the
    /// channel message to send.
    pub fn seal(&mut self, data: &[u8]) -> Result<Vec<u8>, ChannelError> {
        if self.failed {
            return Err(ChannelError::Failed);
        }
        if data.len() > MAX_RECORD_DATA {
            return Err(ChannelError::RecordTooLarge {
                len: data.len(),
                max: MAX_RECORD_DATA,
            });
        }
        let records = self.records_since_update + 1;
        let bytes = self.bytes_since_update.saturating_add(data.len() as u64);
        let update = self.update_requested
            || records >= self.rekey.update_after_records
            || bytes >= self.rekey.update_after_bytes;

        let mut plain = Zeroizing::new(Vec::with_capacity(1 + data.len()));
        plain.push(if update { RECORD_FLAG_KEY_UPDATE } else { 0 });
        plain.extend_from_slice(data);
        let mut out = vec![0u8; 1 + plain.len() + TAG_LEN];
        out[0] = TYPE_RECORD;
        let written = match self.state.write_message(&plain, &mut out[1..]) {
            Ok(written) => written,
            Err(err) => {
                self.failed = true;
                return Err(ChannelError::Noise(err));
            }
        };
        out.truncate(1 + written);

        if update {
            self.state.rekey_outgoing();
            self.records_since_update = 0;
            self.bytes_since_update = 0;
            self.update_requested = false;
        } else {
            self.records_since_update = records;
            self.bytes_since_update = bytes;
        }
        Ok(out)
    }

    /// Opens a record and returns its data.
    pub fn open(&mut self, message: &[u8]) -> Result<Vec<u8>, ChannelError> {
        if self.failed {
            return Err(ChannelError::Failed);
        }
        let result = self.open_inner(message);
        if result.is_err() {
            self.failed = true;
        }
        result
    }

    fn open_inner(&mut self, message: &[u8]) -> Result<Vec<u8>, ChannelError> {
        let body = expect_type(message, TYPE_RECORD)?;
        if body.len() > MAX_NOISE_MESSAGE_LEN {
            return Err(ChannelError::RecordTooLarge {
                len: body.len(),
                max: MAX_NOISE_MESSAGE_LEN,
            });
        }
        if body.len() < TAG_LEN + 1 {
            return Err(ChannelError::RecordTooShort);
        }
        let mut plain = vec![0u8; body.len()];
        let len = self
            .state
            .read_message(body, &mut plain)
            .map_err(|_| ChannelError::Decrypt)?;
        plain.truncate(len);
        let Some(&flags) = plain.first() else {
            return Err(ChannelError::RecordTooShort);
        };
        if flags & !RECORD_FLAG_KEY_UPDATE != 0 {
            plain.zeroize();
            return Err(ChannelError::UnknownRecordFlags(flags));
        }
        if flags & RECORD_FLAG_KEY_UPDATE != 0 {
            self.state.rekey_incoming();
        }
        plain.copy_within(1.., 0);
        plain.truncate(len - 1);
        Ok(plain)
    }
}

impl fmt::Debug for Transport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Transport")
            .field("version", &self.version)
            .field("remote", &self.remote)
            .field("initiator", &self.is_initiator())
            .field("established_at_ms", &self.established_at_ms)
            .field("failed", &self.failed)
            .finish_non_exhaustive()
    }
}

/// A Noise builder for `version`'s suite.
fn builder<'a>(version: ProtocolVersion) -> Result<snow::Builder<'a>, ChannelError> {
    let suite = version
        .noise_suite()
        .ok_or(ChannelError::UnsupportedVersion(version))?;
    debug_assert!(version != ProtocolVersion::V1 || suite == NOISE_SUITE_V1);
    let params: NoiseParams = suite.parse().map_err(ChannelError::Noise)?;
    Ok(snow::Builder::new(params))
}

/// The body of `message`, if its type byte is `expected`.
fn expect_type(message: &[u8], expected: u8) -> Result<&[u8], ChannelError> {
    match message.split_first() {
        None => Err(ChannelError::EmptyMessage),
        Some((&found, body)) if found == expected => Ok(body),
        Some((&found, _)) => Err(ChannelError::UnexpectedMessage { expected, found }),
    }
}

/// Writes the next handshake message, with an empty payload, as a channel
/// message of type `message_type`.
fn write_handshake(
    handshake: &mut snow::HandshakeState,
    message_type: u8,
) -> Result<Vec<u8>, ChannelError> {
    let mut out = vec![0u8; 1 + HANDSHAKE_BUF_LEN];
    out[0] = message_type;
    let written = handshake
        .write_message(&[], &mut out[1..])
        .map_err(ChannelError::Noise)?;
    out.truncate(1 + written);
    Ok(out)
}

/// Reads the next handshake message, which must be of type `message_type`
/// and carry no payload.
fn read_handshake(
    handshake: &mut snow::HandshakeState,
    message: &[u8],
    message_type: u8,
) -> Result<(), ChannelError> {
    let body = expect_type(message, message_type)?;
    if body.len() > MAX_NOISE_MESSAGE_LEN {
        return Err(ChannelError::HandshakeFailed);
    }
    let mut payload = Zeroizing::new(vec![0u8; body.len()]);
    let len = handshake
        .read_message(body, &mut payload)
        .map_err(|_| ChannelError::HandshakeFailed)?;
    if len != 0 {
        return Err(ChannelError::HandshakePayload);
    }
    Ok(())
}
