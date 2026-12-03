//! The relay protocol: how two ends talk end to end through a relay that
//! forwards their bytes and can't read them.
//!
//! The two ends are the *desktop*, which starts a channel (the Noise
//! initiator), and the *host*, the machine that runs sessions (the
//! responder). The protocol is layered:
//!
//! 1. **Bootstrap** ([`bootstrap`]): two cleartext messages in which the ends
//!    agree on a protocol version. Their layout is frozen for every version.
//! 2. **Channel** ([`channel`]): a `Noise_IK_25519_ChaChaPoly_BLAKE2s`
//!    handshake whose prologue binds both bootstrap messages, then records
//!    sealed with the keys it yields, rekeyed in-band and by re-handshake.
//! 3. **Link** ([`link`]): per-hop ordered, acknowledged delivery of channel
//!    messages, with bounded queues and a reset on overflow. It sits under
//!    the channel and carries it; the relay terminates it on each hop.
//! 4. **Streams** ([`mux`], driven by [`endpoint`]): inside the records,
//!    messages cut into fragments and multiplexed on streams with credit and
//!    priority classes, sent on a fixed tick and padded to size buckets, and
//!    moved to a new channel when the old one is due for a re-handshake.
//! 5. **Schema** ([`schema`], encoded by [`codec`], driven by [`peer`]): the
//!    versioned messages about sessions — listing, opening with a resume
//!    position, commands, events — with capability flags and a
//!    must-understand bit on every field.
//!
//! [`memory`] is an in-memory transport for tests that loses, repeats,
//! reorders and stalls frames from a seed.
//!
//! The crate is pure: no async runtime, no sockets, no clock. Callers move
//! bytes and pass the time in. `docs/RELAY_PROTOCOL.md` describes every byte.

pub mod bootstrap;
pub mod channel;
pub mod codec;
pub mod endpoint;
pub mod link;
pub mod memory;
pub mod mux;
pub mod peer;
pub mod schema;
pub mod version;

pub use bootstrap::{BootstrapError, Id, ReplyStatus};
pub use channel::{
    respond, ChannelError, HelloOutcome, Initiator, InitiatorConfig, InitiatorHandshake,
    PendingInitiator, PublicKey, RekeyPolicy, ResponderConfig, ResponderHandshake, StaticKeypair,
    Transport,
};
pub use codec::DecodeError;
pub use endpoint::{Endpoint, EndpointConfig, EndpointError, EndpointEvent, OutRecord};
pub use link::{ChannelId, Link, LinkConfig, LinkError, TraceId};
pub use mux::{Class, Mux, MuxError, MuxEvent, Padding, StreamId};
pub use peer::{Incoming, Peer, PeerError};
pub use schema::Message;
pub use version::{ProtocolVersion, VersionPolicy};
