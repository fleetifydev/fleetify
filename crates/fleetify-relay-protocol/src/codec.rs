//! The schema's encoding: a deterministic tag-length-value format.
//!
//! A message is a sequence of fields. Each field is
//!
//! ```text
//! key: varint     (number << 1) | must_understand
//! len: varint     the value's length in bytes
//! value: len bytes
//! ```
//!
//! Varints are unsigned LEB128 in their shortest form. Every field has a
//! length, so a receiver can step over a field it doesn't know; the
//! must-understand bit tells it whether it may. A value is an unsigned
//! integer (one varint filling the value), a boolean (the integer 0 or 1), a
//! UTF-8 string, raw bytes, a nested message, or a list (a varint count, then
//! each item as a varint length and its bytes).
//!
//! **One value, one encoding.** Fields come in strictly ascending order of
//! number, each at most once; an absent optional field is left out, a
//! present one is always written, even when it is zero or empty; a known
//! field carries the must-understand bit its definition gives it. The decoder
//! refuses anything else: a longer varint than needed, fields out of order or
//! repeated, trailing bytes in a value, a wrong must-understand bit. So the
//! bytes of a message are a function of its value, and can be hashed or
//! compared.

use std::fmt;

/// The longest encoded message, in bytes. A message is reassembled from
/// records before it is decoded, so this bounds that buffer too.
pub const MAX_MESSAGE_LEN: usize = 4 * 1024 * 1024;

/// The deepest nesting of messages inside one another.
pub const MAX_DEPTH: u32 = 16;

/// The longest ID (session, command, prompt, tool call), in bytes.
pub const MAX_ID_LEN: usize = 256;

/// Why a message can't be decoded.
///
/// [`DecodeError::must_deny`] separates two kinds. A message that carries
/// something this version doesn't understand but was told it must
/// ([`UnknownCritical`](DecodeError::UnknownCritical),
/// [`UnknownValue`](DecodeError::UnknownValue)) is denied: refused with an
/// answer, never acted on in part. Any other error means the bytes break the
/// encoding, which only a faulty peer does.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum DecodeError {
    #[error("{ty} is malformed: {reason}")]
    Malformed {
        ty: &'static str,
        reason: &'static str,
    },
    #[error("{ty} lacks its required field {field}")]
    MissingField { ty: &'static str, field: u32 },
    #[error("{ty} carries field {field}, marked must-understand, which this version doesn't know")]
    UnknownCritical { ty: &'static str, field: u32 },
    #[error("{ty} field {field} holds {value}, which this version doesn't know")]
    UnknownValue {
        ty: &'static str,
        field: u32,
        value: u64,
    },
    #[error("the message is {len} bytes, above the limit of {max}")]
    TooLarge { len: usize, max: usize },
    #[error("the message nests deeper than {max} levels")]
    TooDeep { max: u32 },
}

impl DecodeError {
    /// Whether the message must be denied: it carries a field, variant or
    /// value this version doesn't know and may not ignore.
    pub fn must_deny(&self) -> bool {
        matches!(
            self,
            Self::UnknownCritical { .. } | Self::UnknownValue { .. }
        )
    }
}

/// A type with a wire encoding.
pub trait Wire: Sized {
    /// The type's name, for errors.
    const NAME: &'static str;

    /// Writes the type's fields, in ascending order of number.
    fn encode_fields(&self, w: &mut Writer);

    /// Reads the type's fields. It must read until [`Reader::next_field`] returns
    /// `None`, and hand every field it doesn't know to [`Field::skip_unknown`]
    /// or [`Field::deny_unknown`].
    fn decode_fields(r: &mut Reader<'_>) -> Result<Self, DecodeError>;
}

/// The bytes of `value`.
pub fn encode<T: Wire>(value: &T) -> Vec<u8> {
    let mut writer = Writer::default();
    value.encode_fields(&mut writer);
    writer.buf
}

/// The value encoded in `bytes`.
pub fn decode<T: Wire>(bytes: &[u8]) -> Result<T, DecodeError> {
    if bytes.len() > MAX_MESSAGE_LEN {
        return Err(DecodeError::TooLarge {
            len: bytes.len(),
            max: MAX_MESSAGE_LEN,
        });
    }
    decode_at(bytes, 0)
}

fn decode_at<T: Wire>(bytes: &[u8], depth: u32) -> Result<T, DecodeError> {
    if depth > MAX_DEPTH {
        return Err(DecodeError::TooDeep { max: MAX_DEPTH });
    }
    let mut reader = Reader {
        ty: T::NAME,
        rest: bytes,
        last: 0,
        depth,
    };
    let value = T::decode_fields(&mut reader)?;
    if !reader.rest.is_empty() {
        return Err(malformed(T::NAME, "fields left unread"));
    }
    Ok(value)
}

/// A reader over the fields of `bytes`, for looking into a message that
/// failed to decode.
pub(crate) fn reader<'a>(ty: &'static str, bytes: &'a [u8]) -> Reader<'a> {
    Reader {
        ty,
        rest: bytes,
        last: 0,
        depth: 0,
    }
}

pub(crate) fn malformed(ty: &'static str, reason: &'static str) -> DecodeError {
    DecodeError::Malformed { ty, reason }
}

/// `value`, or [`DecodeError::MissingField`] for a required field that was
/// absent.
pub fn required<T>(value: Option<T>, ty: &'static str, field: u32) -> Result<T, DecodeError> {
    value.ok_or(DecodeError::MissingField { ty, field })
}

/// Appends `value` as an unsigned LEB128 varint in its shortest form.
pub(crate) fn put_varint(out: &mut Vec<u8>, mut value: u64) {
    while value >= 0x80 {
        out.push((value as u8) | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
}

/// Reads a varint from the start of `bytes`: its value and length. Refuses a
/// truncated varint, one longer than its shortest form, and one above
/// `u64::MAX`.
pub(crate) fn read_varint(bytes: &[u8]) -> Result<(u64, usize), &'static str> {
    let mut value: u64 = 0;
    for (i, &byte) in bytes.iter().enumerate().take(10) {
        if i == 9 && byte > 0x01 {
            return Err("a varint above 64 bits");
        }
        value |= u64::from(byte & 0x7f) << (7 * i);
        if byte & 0x80 == 0 {
            if i > 0 && byte == 0 {
                return Err("a varint longer than its shortest form");
            }
            return Ok((value, i + 1));
        }
    }
    // Ten bytes always end the loop above, so fewer were left.
    Err("a truncated varint")
}

/// Writes a message's fields. Fields must be written in strictly ascending
/// order of number.
#[derive(Default)]
pub struct Writer {
    buf: Vec<u8>,
    last: u32,
}

impl Writer {
    fn key(&mut self, number: u32, must_understand: bool) {
        debug_assert!(
            number > self.last,
            "fields must be written in ascending order"
        );
        self.last = number;
        put_varint(
            &mut self.buf,
            (u64::from(number) << 1) | u64::from(must_understand),
        );
    }

    /// A field holding raw bytes.
    pub fn bytes(&mut self, number: u32, must_understand: bool, value: &[u8]) {
        self.key(number, must_understand);
        put_varint(&mut self.buf, value.len() as u64);
        self.buf.extend_from_slice(value);
    }

    /// A field holding an unsigned integer.
    pub fn uint(&mut self, number: u32, must_understand: bool, value: u64) {
        let mut inner = Vec::with_capacity(10);
        put_varint(&mut inner, value);
        self.bytes(number, must_understand, &inner);
    }

    /// A field holding a boolean.
    pub fn bool(&mut self, number: u32, must_understand: bool, value: bool) {
        self.uint(number, must_understand, u64::from(value));
    }

    /// A field holding a string.
    pub fn str(&mut self, number: u32, must_understand: bool, value: &str) {
        self.bytes(number, must_understand, value.as_bytes());
    }

    /// A field holding a nested message.
    pub fn message<T: Wire>(&mut self, number: u32, must_understand: bool, value: &T) {
        let inner = encode(value);
        self.bytes(number, must_understand, &inner);
    }

    /// A field holding an empty message: a union variant that carries
    /// nothing.
    pub fn empty(&mut self, number: u32, must_understand: bool) {
        self.bytes(number, must_understand, &[]);
    }

    /// A field holding a list of messages.
    pub fn list<T: Wire>(&mut self, number: u32, must_understand: bool, items: &[T]) {
        let mut inner = Vec::new();
        put_varint(&mut inner, items.len() as u64);
        for item in items {
            let encoded = encode(item);
            put_varint(&mut inner, encoded.len() as u64);
            inner.extend_from_slice(&encoded);
        }
        self.bytes(number, must_understand, &inner);
    }

    /// An optional unsigned integer: written only when present.
    pub fn opt_uint(&mut self, number: u32, must_understand: bool, value: Option<u64>) {
        if let Some(value) = value {
            self.uint(number, must_understand, value);
        }
    }

    /// An optional string: written only when present.
    pub fn opt_str(&mut self, number: u32, must_understand: bool, value: Option<&str>) {
        if let Some(value) = value {
            self.str(number, must_understand, value);
        }
    }

    /// Optional bytes: written only when present.
    pub fn opt_bytes(&mut self, number: u32, must_understand: bool, value: Option<&[u8]>) {
        if let Some(value) = value {
            self.bytes(number, must_understand, value);
        }
    }

    /// An optional nested message: written only when present.
    pub fn opt_message<T: Wire>(&mut self, number: u32, must_understand: bool, value: Option<&T>) {
        if let Some(value) = value {
            self.message(number, must_understand, value);
        }
    }
}

/// Reads a message's fields in order.
pub struct Reader<'a> {
    ty: &'static str,
    rest: &'a [u8],
    last: u32,
    depth: u32,
}

impl<'a> Reader<'a> {
    /// The next field, or `None` at the end of the message.
    pub fn next_field(&mut self) -> Result<Option<Field<'a>>, DecodeError> {
        if self.rest.is_empty() {
            return Ok(None);
        }
        let ty = self.ty;
        let (key, used) = read_varint(self.rest).map_err(|reason| malformed(ty, reason))?;
        self.rest = &self.rest[used..];
        let number = u32::try_from(key >> 1)
            .ok()
            .filter(|&n| n > 0)
            .ok_or_else(|| malformed(ty, "a field number outside 1..=2^32-1"))?;
        if number <= self.last {
            return Err(malformed(ty, "fields out of order or repeated"));
        }
        self.last = number;
        let (len, used) = read_varint(self.rest).map_err(|reason| malformed(ty, reason))?;
        self.rest = &self.rest[used..];
        let len = usize::try_from(len)
            .ok()
            .filter(|&len| len <= self.rest.len())
            .ok_or_else(|| malformed(ty, "a field runs past the end of its message"))?;
        let (value, rest) = self.rest.split_at(len);
        self.rest = rest;
        Ok(Some(Field {
            ty,
            number,
            must_understand: key & 1 == 1,
            value,
            depth: self.depth,
        }))
    }
}

/// One field of a message being read.
pub struct Field<'a> {
    ty: &'static str,
    /// The field's number.
    pub number: u32,
    /// The field's must-understand bit.
    pub must_understand: bool,
    value: &'a [u8],
    depth: u32,
}

impl fmt::Debug for Field<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Field")
            .field("ty", &self.ty)
            .field("number", &self.number)
            .field("must_understand", &self.must_understand)
            .field("len", &self.value.len())
            .finish()
    }
}

impl<'a> Field<'a> {
    /// The field's value bytes, unread.
    pub(crate) fn raw(&self) -> &'a [u8] {
        self.value
    }

    /// Checks that a known field carries the must-understand bit its
    /// definition gives it.
    fn known(&self, must_understand: bool) -> Result<&'a [u8], DecodeError> {
        if self.must_understand != must_understand {
            return Err(malformed(
                self.ty,
                "a known field carries the wrong must-understand bit",
            ));
        }
        Ok(self.value)
    }

    /// A field this version doesn't know: ignored, unless it is marked
    /// must-understand.
    pub fn skip_unknown(self) -> Result<(), DecodeError> {
        if self.must_understand {
            Err(DecodeError::UnknownCritical {
                ty: self.ty,
                field: self.number,
            })
        } else {
            Ok(())
        }
    }

    /// A field this version doesn't know, in a place where nothing unknown
    /// may be ignored (the variant of a call): denied whatever its bit.
    pub fn deny_unknown(self) -> DecodeError {
        DecodeError::UnknownCritical {
            ty: self.ty,
            field: self.number,
        }
    }

    /// An unsigned integer.
    pub fn uint(self, must_understand: bool) -> Result<u64, DecodeError> {
        let value = self.known(must_understand)?;
        let (n, used) = read_varint(value).map_err(|reason| malformed(self.ty, reason))?;
        if used != value.len() {
            return Err(malformed(self.ty, "an integer with trailing bytes"));
        }
        Ok(n)
    }

    /// An unsigned integer that fits 32 bits.
    pub fn u32(self, must_understand: bool) -> Result<u32, DecodeError> {
        let ty = self.ty;
        u32::try_from(self.uint(must_understand)?)
            .map_err(|_| malformed(ty, "an integer above 32 bits"))
    }

    /// A boolean: the integer 0 or 1.
    pub fn bool(self, must_understand: bool) -> Result<bool, DecodeError> {
        let ty = self.ty;
        match self.uint(must_understand)? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(malformed(ty, "a boolean other than 0 or 1")),
        }
    }

    /// Raw bytes, at most `max` of them.
    pub fn bytes(self, must_understand: bool, max: usize) -> Result<Vec<u8>, DecodeError> {
        let value = self.known(must_understand)?;
        if value.len() > max {
            return Err(malformed(self.ty, "a byte string above its limit"));
        }
        Ok(value.to_vec())
    }

    /// A UTF-8 string.
    pub fn string(self, must_understand: bool) -> Result<String, DecodeError> {
        let value = self.known(must_understand)?;
        String::from_utf8(value.to_vec())
            .map_err(|_| malformed(self.ty, "a string that isn't UTF-8"))
    }

    /// An ID: a non-empty UTF-8 string of at most [`MAX_ID_LEN`] bytes.
    pub fn id(self, must_understand: bool) -> Result<String, DecodeError> {
        let ty = self.ty;
        let id = self.string(must_understand)?;
        if id.is_empty() || id.len() > MAX_ID_LEN {
            return Err(malformed(ty, "an ID must be 1 to 256 bytes"));
        }
        Ok(id)
    }

    /// A nested message.
    pub fn message<T: Wire>(self, must_understand: bool) -> Result<T, DecodeError> {
        let value = self.known(must_understand)?;
        decode_at(value, self.depth + 1)
    }

    /// An empty message: a union variant that carries nothing. Fields inside
    /// it follow the usual rule: ignored, unless marked must-understand.
    pub fn empty(self, must_understand: bool) -> Result<(), DecodeError> {
        self.message::<Empty>(must_understand).map(|_| ())
    }

    /// A list of at most `max` messages.
    pub fn list<T: Wire>(self, must_understand: bool, max: usize) -> Result<Vec<T>, DecodeError> {
        let ty = self.ty;
        let depth = self.depth + 1;
        let mut rest = self.known(must_understand)?;
        let (count, used) = read_varint(rest).map_err(|reason| malformed(ty, reason))?;
        rest = &rest[used..];
        let count = usize::try_from(count)
            .ok()
            .filter(|&count| count <= max && count <= rest.len())
            .ok_or_else(|| malformed(ty, "a list longer than its limit"))?;
        let mut items = Vec::with_capacity(count);
        for _ in 0..count {
            let (len, used) = read_varint(rest).map_err(|reason| malformed(ty, reason))?;
            rest = &rest[used..];
            let len = usize::try_from(len)
                .ok()
                .filter(|&len| len <= rest.len())
                .ok_or_else(|| malformed(ty, "a list item runs past the end of its list"))?;
            let (item, tail) = rest.split_at(len);
            rest = tail;
            items.push(decode_at(item, depth)?);
        }
        if !rest.is_empty() {
            return Err(malformed(ty, "a list with trailing bytes"));
        }
        Ok(items)
    }

    /// A value of a closed enum: one this version doesn't know is denied.
    pub fn closed_enum<E: ClosedEnum>(self, must_understand: bool) -> Result<E, DecodeError> {
        let (ty, field) = (self.ty, self.number);
        let value = self.uint(must_understand)?;
        E::from_wire(value).ok_or(DecodeError::UnknownValue { ty, field, value })
    }

    /// A value of an open enum: one this version doesn't know is kept as
    /// unknown.
    pub fn open_enum<E: OpenEnum>(self, must_understand: bool) -> Result<E, DecodeError> {
        Ok(E::from_wire(self.uint(must_understand)?))
    }
}

/// An enum whose unknown values are denied: a value the receiver doesn't
/// know changes what it would be allowed to do.
pub trait ClosedEnum: Sized {
    fn to_wire(&self) -> u64;
    fn from_wire(value: u64) -> Option<Self>;
}

/// An enum whose unknown values are kept: a value the receiver doesn't know
/// is shown as unknown and changes nothing it may do.
pub trait OpenEnum: Sized {
    fn to_wire(&self) -> u64;
    fn from_wire(value: u64) -> Self;
}

/// The empty message.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Empty;

impl Wire for Empty {
    const NAME: &'static str = "Empty";

    fn encode_fields(&self, _w: &mut Writer) {}

    fn decode_fields(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        while let Some(field) = r.next_field()? {
            field.skip_unknown()?;
        }
        Ok(Self)
    }
}
