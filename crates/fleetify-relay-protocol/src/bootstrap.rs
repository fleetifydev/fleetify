//! The bootstrap: the two cleartext messages that come before the Noise
//! handshake, in which the ends agree on a protocol version.
//!
//! **The layout of both messages is frozen.** No protocol version changes
//! it, so an end of any version can read the other's offer and say which
//! versions it speaks, even when they share none: an end that is too old can
//! still be told so. Anything later versions need to add goes in the trailing
//! extension block, which this layout carries without reading.
//!
//! Integers are big-endian. `docs/RELAY_PROTOCOL.md` gives the layout byte
//! by byte.
//!
//! Nothing here is authenticated by itself. Both messages, byte for byte, go
//! into the Noise prologue ([`crate::channel::prologue`]), so a change the
//! relay makes to either one fails the handshake.

use std::fmt;

use crate::version::MAX_OFFERS;

/// The four bytes after the type byte of both bootstrap messages: `FRLY`.
pub const MAGIC: [u8; 4] = *b"FRLY";

/// The type byte of the initiator's [`Hello`].
pub const TYPE_HELLO: u8 = 0x01;

/// The type byte of the responder's [`Reply`].
pub const TYPE_REPLY: u8 = 0x02;

/// The longest organisation or host ID, in bytes.
pub const MAX_ID_LEN: usize = 64;

/// The longest extension block, in bytes.
pub const MAX_EXT_LEN: usize = 1024;

/// Why a bootstrap message can't be read.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum BootstrapError {
    #[error("the message ends early")]
    Truncated,
    #[error("the message has bytes after its extension block")]
    TrailingBytes,
    #[error("the message's type byte is {0:#04x}, not the one expected")]
    WrongType(u8),
    #[error("the message doesn't carry the bootstrap magic")]
    BadMagic,
    #[error("the message is malformed: {0}")]
    Malformed(&'static str),
}

/// An organisation or host ID: 1 to [`MAX_ID_LEN`] opaque bytes.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct Id(Vec<u8>);

impl Id {
    /// The ID made of `bytes`, which must be 1 to [`MAX_ID_LEN`] long.
    pub fn new(bytes: impl Into<Vec<u8>>) -> Result<Self, BootstrapError> {
        let bytes = bytes.into();
        if bytes.is_empty() || bytes.len() > MAX_ID_LEN {
            return Err(BootstrapError::Malformed("an ID must be 1 to 64 bytes"));
        }
        Ok(Self(bytes))
    }

    /// The ID's bytes.
    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }
}

impl fmt::Debug for Id {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match std::str::from_utf8(&self.0) {
            Ok(text) if text.chars().all(|c| c.is_ascii_graphic()) => {
                write!(f, "Id({text:?})")
            }
            _ => {
                f.write_str("Id(0x")?;
                for byte in &self.0 {
                    write!(f, "{byte:02x}")?;
                }
                f.write_str(")")
            }
        }
    }
}

/// The initiator's first message: the versions it speaks, the lowest it
/// accepts, and the organisation and host it wants to reach.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hello {
    /// The lowest version the initiator accepts.
    pub min_version: u16,
    /// The versions the initiator speaks: 1 to [`MAX_OFFERS`] of them,
    /// strictly ascending, none of them 0.
    pub offers: Vec<u16>,
    /// The organisation the host belongs to.
    pub org_id: Id,
    /// The host the initiator wants to reach.
    pub host_id: Id,
    /// The extension block. This layout sends it empty and reads it without
    /// looking inside; the prologue covers it.
    pub ext: Vec<u8>,
}

impl Hello {
    /// The message's bytes, type byte included, or why the fields break the
    /// layout's rules.
    pub fn encode(&self) -> Result<Vec<u8>, BootstrapError> {
        check_offers(&self.offers)?;
        check_ext(&self.ext)?;
        let mut out = Vec::with_capacity(16 + 2 * self.offers.len() + 2 * MAX_ID_LEN);
        out.push(TYPE_HELLO);
        out.extend_from_slice(&MAGIC);
        out.extend_from_slice(&self.min_version.to_be_bytes());
        put_offers(&mut out, &self.offers);
        put_id(&mut out, &self.org_id);
        put_id(&mut out, &self.host_id);
        put_ext(&mut out, &self.ext);
        Ok(out)
    }

    /// Reads a Hello. Every rule of the frozen layout is checked.
    pub fn decode(bytes: &[u8]) -> Result<Self, BootstrapError> {
        let mut r = Cursor::new(bytes);
        r.header(TYPE_HELLO)?;
        let min_version = r.u16()?;
        let offers = r.offers()?;
        let org_id = r.id()?;
        let host_id = r.id()?;
        let ext = r.ext()?;
        r.end()?;
        Ok(Self {
            min_version,
            offers,
            org_id,
            host_id,
            ext,
        })
    }
}

/// What the responder made of a [`Hello`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ReplyStatus {
    /// The responder accepts the version in [`Reply::chosen`]. Byte `0x00`.
    Accepted,
    /// The ends share no version at or above both minimums. Byte `0x01`.
    NoCommonVersion,
    /// Every version the initiator offers is below the responder's minimum:
    /// the initiator needs updating. Byte `0x02`.
    InitiatorTooOld,
    /// Every version the responder speaks is below the initiator's minimum:
    /// the responder needs updating. Byte `0x03`.
    ResponderTooOld,
    /// The organisation or host ID isn't the responder's. Byte `0x04`.
    WrongHost,
    /// A refusal for a reason this layout doesn't name. Read as a refusal.
    Other(u8),
}

impl ReplyStatus {
    /// The status's byte.
    pub fn to_byte(self) -> u8 {
        match self {
            Self::Accepted => 0x00,
            Self::NoCommonVersion => 0x01,
            Self::InitiatorTooOld => 0x02,
            Self::ResponderTooOld => 0x03,
            Self::WrongHost => 0x04,
            Self::Other(byte) => byte,
        }
    }

    /// The status a byte stands for.
    pub fn from_byte(byte: u8) -> Self {
        match byte {
            0x00 => Self::Accepted,
            0x01 => Self::NoCommonVersion,
            0x02 => Self::InitiatorTooOld,
            0x03 => Self::ResponderTooOld,
            0x04 => Self::WrongHost,
            other => Self::Other(other),
        }
    }
}

/// The responder's answer to a [`Hello`]: the version it chose, or why it
/// refused, and in both cases the versions it speaks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reply {
    pub status: ReplyStatus,
    /// The version chosen: non-zero when the status is
    /// [`ReplyStatus::Accepted`], 0 otherwise.
    pub chosen: u16,
    /// The lowest version the responder accepts.
    pub min_version: u16,
    /// The versions the responder speaks, with the same rules as
    /// [`Hello::offers`].
    pub offers: Vec<u16>,
    /// The extension block, as in [`Hello::ext`].
    pub ext: Vec<u8>,
}

impl Reply {
    /// The message's bytes, type byte included, or why the fields break the
    /// layout's rules.
    pub fn encode(&self) -> Result<Vec<u8>, BootstrapError> {
        check_offers(&self.offers)?;
        check_ext(&self.ext)?;
        check_status(self.status, self.chosen)?;
        let mut out = Vec::with_capacity(16 + 2 * self.offers.len());
        out.push(TYPE_REPLY);
        out.extend_from_slice(&MAGIC);
        out.push(self.status.to_byte());
        out.extend_from_slice(&self.chosen.to_be_bytes());
        out.extend_from_slice(&self.min_version.to_be_bytes());
        put_offers(&mut out, &self.offers);
        put_ext(&mut out, &self.ext);
        Ok(out)
    }

    /// Reads a Reply. Every rule of the frozen layout is checked.
    pub fn decode(bytes: &[u8]) -> Result<Self, BootstrapError> {
        let mut r = Cursor::new(bytes);
        r.header(TYPE_REPLY)?;
        let status = ReplyStatus::from_byte(r.u8()?);
        let chosen = r.u16()?;
        let min_version = r.u16()?;
        let offers = r.offers()?;
        let ext = r.ext()?;
        r.end()?;
        check_status(status, chosen)?;
        Ok(Self {
            status,
            chosen,
            min_version,
            offers,
            ext,
        })
    }
}

fn check_offers(offers: &[u16]) -> Result<(), BootstrapError> {
    if offers.is_empty() || offers.len() > MAX_OFFERS {
        return Err(BootstrapError::Malformed(
            "1 to 32 versions must be offered",
        ));
    }
    if offers.contains(&0) {
        return Err(BootstrapError::Malformed("0 is not a version"));
    }
    if offers.windows(2).any(|pair| pair[0] >= pair[1]) {
        return Err(BootstrapError::Malformed(
            "offers must be strictly ascending",
        ));
    }
    Ok(())
}

fn check_ext(ext: &[u8]) -> Result<(), BootstrapError> {
    if ext.len() > MAX_EXT_LEN {
        return Err(BootstrapError::Malformed(
            "the extension block is longer than 1024 bytes",
        ));
    }
    Ok(())
}

fn check_status(status: ReplyStatus, chosen: u16) -> Result<(), BootstrapError> {
    if (status == ReplyStatus::Accepted) != (chosen != 0) {
        return Err(BootstrapError::Malformed(
            "a version is chosen exactly when the status is accepted",
        ));
    }
    Ok(())
}

// The writers below run after the checks above, so the counts and lengths
// fit their fields: at most 32 offers, IDs of at most 64 bytes (`Id::new`),
// an extension block of at most 1024 bytes.

fn put_offers(out: &mut Vec<u8>, offers: &[u16]) {
    out.push(offers.len() as u8);
    for offer in offers {
        out.extend_from_slice(&offer.to_be_bytes());
    }
}

fn put_id(out: &mut Vec<u8>, id: &Id) {
    out.push(id.0.len() as u8);
    out.extend_from_slice(&id.0);
}

fn put_ext(out: &mut Vec<u8>, ext: &[u8]) {
    out.extend_from_slice(&(ext.len() as u16).to_be_bytes());
    out.extend_from_slice(ext);
}

/// Reads the frozen layout's fields in order.
struct Cursor<'a> {
    rest: &'a [u8],
}

impl<'a> Cursor<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { rest: bytes }
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8], BootstrapError> {
        if self.rest.len() < n {
            return Err(BootstrapError::Truncated);
        }
        let (head, rest) = self.rest.split_at(n);
        self.rest = rest;
        Ok(head)
    }

    fn u8(&mut self) -> Result<u8, BootstrapError> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> Result<u16, BootstrapError> {
        let bytes = self.take(2)?;
        Ok(u16::from_be_bytes([bytes[0], bytes[1]]))
    }

    fn header(&mut self, expected_type: u8) -> Result<(), BootstrapError> {
        let found = self.u8()?;
        if found != expected_type {
            return Err(BootstrapError::WrongType(found));
        }
        if self.take(4)? != MAGIC {
            return Err(BootstrapError::BadMagic);
        }
        Ok(())
    }

    fn offers(&mut self) -> Result<Vec<u16>, BootstrapError> {
        let count = usize::from(self.u8()?);
        if count == 0 || count > MAX_OFFERS {
            return Err(BootstrapError::Malformed(
                "1 to 32 versions must be offered",
            ));
        }
        let mut offers = Vec::with_capacity(count);
        for _ in 0..count {
            offers.push(self.u16()?);
        }
        check_offers(&offers)?;
        Ok(offers)
    }

    fn id(&mut self) -> Result<Id, BootstrapError> {
        let len = usize::from(self.u8()?);
        Id::new(self.take(len)?.to_vec())
    }

    fn ext(&mut self) -> Result<Vec<u8>, BootstrapError> {
        let len = usize::from(self.u16()?);
        let ext = self.take(len)?.to_vec();
        check_ext(&ext)?;
        Ok(ext)
    }

    fn end(&self) -> Result<(), BootstrapError> {
        if self.rest.is_empty() {
            Ok(())
        } else {
            Err(BootstrapError::TrailingBytes)
        }
    }
}
