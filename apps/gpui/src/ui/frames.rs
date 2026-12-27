//! Keeps moving pictures small. GPUI unpacks all frames of a GIF or a WebP at
//! once, each as large as the whole picture, and has no limit: a file of a few
//! megabytes, or one that only says it is huge, could take all the memory. And
//! it never gets past a broken frame of a GIF.

use std::io::Cursor;

use image::codecs::gif::GifDecoder;
use image::codecs::webp::WebPDecoder;
use image::{AnimationDecoder as _, ImageDecoder as _};

/// The most bytes that a picture may take once it is unpacked.
const MOST: u64 = 128 * 1024 * 1024;

/// How much a picture takes that is this large.
fn unpacked([width, height]: [u64; 2]) -> u64 {
    // Neither is more than four bytes long.
    width * height * 4
}

/// The GIF as it may be unpacked: with its first frame only if all of them are
/// too much, and not at all if that one is too. It ends before the first frame
/// that is broken: GPUI would try that one again for ever.
pub fn gif(mut bytes: Vec<u8>) -> Option<Vec<u8>> {
    const END: u8 = 0x3b;
    let mut walk = Walk {
        bytes: &bytes,
        at: 6,
    };
    let whole = unpacked(walk.size()?);
    let flags = walk.byte()?;
    walk.skip(2 + colors(flags))?;
    // One may be larger than the picture that it is in.
    let mut total = unpacked(walk.frame()?).max(whole);
    if total > MOST {
        return None;
    }
    let mut ends = vec![walk.at];
    while let Some(frame) = walk.frame() {
        total = total.saturating_add(unpacked(frame).max(whole));
        ends.push(walk.at);
    }
    if total > MOST {
        ends.truncate(1);
    }
    bytes.truncate(*ends.last()?);
    bytes.push(END);
    let decoder = GifDecoder::new(Cursor::new(&bytes)).ok()?;
    let sound = decoder.into_frames().take_while(Result::is_ok).count();
    let end = *ends.get(sound.checked_sub(1)?)?;
    bytes.truncate(end);
    bytes.push(END);
    Some(bytes)
}

/// How long the table of colors is that these flags tell of.
fn colors(flags: u8) -> usize {
    if flags & 0x80 == 0 {
        0
    } else {
        3 << ((flags & 7) + 1)
    }
}

/// Goes through a GIF without unpacking it.
struct Walk<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Walk<'_> {
    fn skip(&mut self, count: usize) -> Option<()> {
        self.at = self.at.checked_add(count)?;
        (self.at <= self.bytes.len()).then_some(())
    }

    fn byte(&mut self) -> Option<u8> {
        let byte = *self.bytes.get(self.at)?;
        self.at += 1;
        Some(byte)
    }

    fn size(&mut self) -> Option<[u64; 2]> {
        let mut side = || Some(u64::from(u16::from_le_bytes([self.byte()?, self.byte()?])));
        Some([side()?, side()?])
    }

    /// Past the next blocks up to an empty one.
    fn blocks(&mut self) -> Option<()> {
        loop {
            match self.byte()? {
                0 => return Some(()),
                count => self.skip(count.into())?,
            }
        }
    }

    /// Past the next frame, if all of it is there. Gives how large it is.
    fn frame(&mut self) -> Option<[u64; 2]> {
        const EXTENSION: u8 = 0x21;
        const FRAME: u8 = 0x2c;
        loop {
            match self.byte()? {
                EXTENSION => self.skip(1)?,
                FRAME => break,
                _ => return None,
            }
            self.blocks()?;
        }
        // Where it lies.
        self.skip(4)?;
        let size = self.size()?;
        let flags = self.byte()?;
        self.skip(colors(flags) + 1)?;
        self.blocks()?;
        Some(size)
    }
}

/// The same for a WebP.
pub fn webp(mut bytes: Vec<u8>) -> Option<Vec<u8>> {
    /// Before the first part, and before each.
    const FILE_HEAD: usize = 12;
    const PART_HEAD: usize = 8;
    /// Where the flags are, and those that promise a part after the frames.
    const FLAGS: usize = 20;
    const LATER: u8 = 0x0c;
    let decoder = WebPDecoder::new(Cursor::new(&bytes)).ok()?;
    let (width, height) = decoder.dimensions();
    let whole = unpacked([width.into(), height.into()]);
    if whole > MOST {
        return None;
    }
    let mut total = 0_u64;
    let mut first_end = None;
    let mut at = FILE_HEAD;
    while let Some(&[a, b, c, d, e, f, g, h]) = bytes.get(at..).and_then(<[u8]>::first_chunk) {
        let size = u32::from_le_bytes([e, f, g, h]) as usize;
        // A part of an odd length is followed by an empty byte.
        at = at.saturating_add(PART_HEAD).saturating_add(size);
        at = at.saturating_add(size % 2);
        if [a, b, c, d] == *b"ANMF" {
            total = total.saturating_add(whole);
            first_end.get_or_insert(at);
        }
    }
    let end = first_end.filter(|end| total > MOST && *end < bytes.len());
    if let Some(end) = end {
        bytes.truncate(end);
        let size = u32::try_from(end - PART_HEAD).ok()?;
        bytes
            .get_mut(4..PART_HEAD)?
            .copy_from_slice(&size.to_le_bytes());
        *bytes.get_mut(FLAGS)? &= !LATER;
    }
    Some(bytes)
}
