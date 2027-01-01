//! Reads a LevelDB, in which Chromium keeps the storage of its pages
//! (<https://github.com/google/leveldb/tree/main/doc>).
//!
//! A reader of our own, since this one only reads. The crates for it bring the
//! database up to date and write to it as they open it, and panic on some files
//! that aren't as they expect. Here such a file is [`Unread::Unknown`].

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use super::web_view::Unread;

/// How large a block may be once it is unpacked. A value is never split, and a
/// page may keep 10 MB.
const LARGEST_BLOCK: usize = 32 * 1024 * 1024;

/// What the database in `dir` has under the keys that start with `prefix`, by
/// the rest of the key.
pub(super) fn values(dir: &Path, prefix: &[u8]) -> Result<BTreeMap<Vec<u8>, Vec<u8>>, Unread> {
    let current = std::fs::read_to_string(dir.join("CURRENT"))?;
    let manifest = current.trim_end();
    if !manifest.starts_with("MANIFEST-") || manifest.contains(['/', '\\']) {
        return Err(Unread::Unknown);
    }
    let manifest = std::fs::read(dir.join(manifest))?;
    let files = Files::read(&manifest).ok_or(Unread::Unknown)?;
    let mut newest = Newest {
        prefix,
        found: BTreeMap::new(),
    };
    for number in &files.tables {
        let table = std::fs::read(dir.join(format!("{number:06}.ldb")));
        // As they were called before.
        let table = table.or_else(|_| std::fs::read(dir.join(format!("{number:06}.sst"))))?;
        read_table(&table, &mut newest).ok_or(Unread::Unknown)?;
    }
    for entry in std::fs::read_dir(dir)? {
        let name = entry?.file_name();
        let number = name.to_str().and_then(|name| name.strip_suffix(".log"));
        let Some(number) = number.and_then(|number| number.parse::<u64>().ok()) else {
            continue;
        };
        // What is in an older one is in the tables.
        if number >= files.first_log || number == files.log_before {
            for batch in records(&std::fs::read(dir.join(name))?) {
                read_batch(&batch, &mut newest).ok_or(Unread::Unknown)?;
            }
        }
    }
    let found = newest.found.into_iter();
    Ok(found
        .filter_map(|(key, (_, value))| Some((key, value?)))
        .collect())
}

/// What was last written under each key, with the number of that write. `None`
/// where it was removed.
struct Newest<'a> {
    prefix: &'a [u8],
    found: BTreeMap<Vec<u8>, (u64, Option<Vec<u8>>)>,
}

impl Newest<'_> {
    fn note(&mut self, key: &[u8], number: u64, value: Option<&[u8]>) {
        let Some(key) = key.strip_prefix(self.prefix) else {
            return;
        };
        let known = self.found.get(key);
        if known.is_none_or(|(known, _)| *known < number) {
            let value = value.map(<[u8]>::to_vec);
            self.found.insert(key.to_vec(), (number, value));
        }
    }
}

/// Which files count. Others may still be there, with values that are gone.
#[derive(Default)]
struct Files {
    tables: BTreeSet<u64>,
    first_log: u64,
    log_before: u64,
}

impl Files {
    fn read(manifest: &[u8]) -> Option<Self> {
        let changes = records(manifest);
        if changes.is_empty() {
            return None;
        }
        let mut files = Self::default();
        for change in &changes {
            let mut change = Bytes(change);
            while !change.0.is_empty() {
                let kind = change.varint()?;
                if (5..=7).contains(&kind) {
                    let _level = change.varint()?;
                }
                match kind {
                    // How keys are sorted, and up to where a level was tidied up.
                    1 | 5 => {
                        change.text()?;
                    }
                    2 => files.first_log = change.varint()?,
                    // The next file's number, and the last write's.
                    3 | 4 => {
                        change.varint()?;
                    }
                    6 => {
                        files.tables.remove(&change.varint()?);
                    }
                    7 => {
                        files.tables.insert(change.varint()?);
                        // Its size, its first key and its last.
                        change.varint()?;
                        change.text()?;
                        change.text()?;
                    }
                    9 => files.log_before = change.varint()?,
                    _ => return None,
                }
            }
        }
        Some(files)
    }
}

/// The records of a log, up to where it breaks off: what was being written as
/// the app ended never counted.
fn records(log: &[u8]) -> Vec<Vec<u8>> {
    const BLOCK: usize = 32 * 1024;
    let mut records = Vec::new();
    let mut begun: Option<Vec<u8>> = None;
    for block in log.chunks(BLOCK) {
        let mut block = Bytes(block);
        // Less than a head is left empty at the end of a block.
        while let Some(head) = block.array::<7>() {
            let [s0, s1, s2, s3, l0, l1, kind] = head;
            let length = u16::from_le_bytes([l0, l1]);
            if kind == 0 && length == 0 {
                break;
            }
            let Some(part) = block.take(length.into()) else {
                return records;
            };
            if checksum([&[kind], part]) != u32::from_le_bytes([s0, s1, s2, s3]) {
                return records;
            }
            match (kind, begun.take()) {
                (1, _) => records.push(part.to_vec()),
                (2, _) => begun = Some(part.to_vec()),
                (3, Some(mut whole)) => {
                    whole.extend_from_slice(part);
                    begun = Some(whole);
                }
                (4, Some(mut whole)) => {
                    whole.extend_from_slice(part);
                    records.push(whole);
                }
                _ => return records,
            }
        }
    }
    records
}

/// Notes what a record of a log wrote.
fn read_batch(batch: &[u8], newest: &mut Newest<'_>) -> Option<()> {
    let mut batch = Bytes(batch);
    let first = u64::from_le_bytes(batch.array()?);
    let count = u32::from_le_bytes(batch.array()?);
    for number in 0..u64::from(count) {
        let is_removed = match batch.array()? {
            [0] => true,
            [1] => false,
            _ => return None,
        };
        let key = batch.text()?;
        let value = if is_removed {
            None
        } else {
            Some(batch.text()?)
        };
        newest.note(key, first.checked_add(number)?, value);
    }
    Some(())
}

/// Notes what a table has.
fn read_table(table: &[u8], newest: &mut Newest<'_>) -> Option<()> {
    const FOOT: usize = 48;
    const MAGIC: u64 = 0xdb47_7524_8b80_fb57;
    let mut foot = Bytes(table.get(table.len().checked_sub(FOOT)?..)?);
    let (_, magic) = foot.0.split_last_chunk()?;
    if u64::from_le_bytes(*magic) != MAGIC {
        return None;
    }
    // Where the filters are, and then the index.
    let _filters = (foot.varint()?, foot.varint()?);
    let index = block(table, foot.varint()?, foot.varint()?)?;
    each_entry(&index, |_, place| {
        let mut place = Bytes(place);
        let entries = block(table, place.varint()?, place.varint()?)?;
        each_entry(&entries, |key, value| {
            let (key, end) = key.split_last_chunk()?;
            let end = u64::from_le_bytes(*end);
            let value = match end & 0xff {
                0 => None,
                1 => Some(value),
                _ => return None,
            };
            newest.note(key, end >> 8, value);
            Some(())
        })
    })
}

/// A block of a table, unpacked.
fn block(table: &[u8], start: u64, size: u64) -> Option<Cow<'_, [u8]>> {
    let size = usize::try_from(size).ok()?;
    let mut rest = Bytes(table.get(usize::try_from(start).ok()?..)?);
    let packed = rest.take(size)?;
    let kind = rest.array()?;
    if checksum([packed, &kind]) != u32::from_le_bytes(rest.array()?) {
        return None;
    }
    match kind {
        [0] => Some(Cow::Borrowed(packed)),
        [1] => {
            let size = snap::raw::decompress_len(packed).ok()?;
            if size > LARGEST_BLOCK {
                return None;
            }
            let block = snap::raw::Decoder::new().decompress_vec(packed);
            block.ok().map(Cow::Owned)
        }
        _ => None,
    }
}

/// Calls `take` with the keys and values of a block, until that gives `None`.
/// Each key says only where it differs from the one before.
fn each_entry(block: &[u8], mut take: impl FnMut(&[u8], &[u8]) -> Option<()>) -> Option<()> {
    // At its end are places to start from, and how many there are.
    let (rest, count) = block.split_last_chunk()?;
    let places = usize::try_from(u32::from_le_bytes(*count)).ok()?;
    let end = rest.len().checked_sub(places.checked_mul(4)?)?;
    let mut entries = Bytes(rest.get(..end)?);
    let mut key = Vec::new();
    while !entries.0.is_empty() {
        let shared = entries.size()?;
        let (own, value) = (entries.size()?, entries.size()?);
        if shared > key.len() {
            return None;
        }
        key.truncate(shared);
        key.extend_from_slice(entries.take(own)?);
        take(&key, entries.take(value)?)?;
    }
    Some(())
}

/// What is left to read. Each read gives `None` where that is too short.
struct Bytes<'a>(&'a [u8]);

impl<'a> Bytes<'a> {
    fn take(&mut self, size: usize) -> Option<&'a [u8]> {
        let (taken, rest) = self.0.split_at_checked(size)?;
        self.0 = rest;
        Some(taken)
    }

    fn array<const SIZE: usize>(&mut self) -> Option<[u8; SIZE]> {
        let (taken, rest) = self.0.split_first_chunk()?;
        self.0 = rest;
        Some(*taken)
    }

    /// A number in as few bytes as it needs, seven bits in each.
    fn varint(&mut self) -> Option<u64> {
        let mut number = 0;
        for shift in (0..u64::BITS).step_by(7) {
            let [byte] = self.array()?;
            number |= u64::from(byte & 0x7f) << shift;
            if byte & 0x80 == 0 {
                return Some(number);
            }
        }
        None
    }

    fn size(&mut self) -> Option<usize> {
        usize::try_from(self.varint()?).ok()
    }

    /// Bytes that say first how many they are.
    fn text(&mut self) -> Option<&'a [u8]> {
        let size = self.size()?;
        self.take(size)
    }
}

/// The CRC-32C of `parts`, changed as LevelDB writes it down.
fn checksum(parts: [&[u8]; 2]) -> u32 {
    const TABLE: [u32; 256] = {
        let mut table = [0; 256];
        let mut at = 0;
        while at < table.len() {
            #[expect(clippy::cast_possible_truncation, reason = "it is below 256")]
            let mut sum = at as u32;
            let mut bit = 0;
            while bit < 8 {
                sum = (sum >> 1) ^ (0x82f6_3b78 * (sum & 1));
                bit += 1;
            }
            table[at] = sum;
            at += 1;
        }
        table
    };
    let bytes = parts.into_iter().flatten();
    let sum = bytes.fold(!0_u32, |sum, byte| {
        let [low, ..] = sum.to_le_bytes();
        TABLE[usize::from(low ^ byte)] ^ (sum >> 8)
    });
    (!sum).rotate_right(15).wrapping_add(0xa282_ead8)
}
