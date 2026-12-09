//! A provider's own files, read the one way the adapters may ([`read`]): a
//! regular file of a bounded size, through one handle, with what the system
//! says of it read through the same handle.
//!
//! A pipe where a provider's file should be (a variable pointed at one,
//! say) would hold a read up until something writes to it, and a device can
//! do the same: anything but a regular file is refused, before it is opened
//! and again through its handle. A read the disk itself holds up (a home on
//! a network share that stopped answering) can't be refused: the listing's
//! deadline covers that (`bounded`).

use std::fs::{File, Metadata, OpenOptions};
use std::io::{self, ErrorKind, Read};
use std::path::Path;

/// The largest file of a provider's that a listing reads whole: a registry,
/// a marker or a lock takes a few hundred bytes, a session's state a few
/// thousand.
pub(super) const MAX_BYTES: u64 = 1024 * 1024;

/// The file at `path`, with what the system says of it, both through one
/// handle. `None` when there is no such file. An error when it can't be
/// read, isn't a regular file, or holds more than `limit` bytes.
pub(super) fn read(path: &Path, limit: u64) -> io::Result<Option<(Vec<u8>, Metadata)>> {
    let Some((file, meta)) = open(path)? else {
        return Ok(None);
    };
    if meta.len() > limit {
        return Err(too_large());
    }
    let mut bytes = Vec::new();
    // It may have grown since: no more than the limit is read.
    file.take(limit.saturating_add(1)).read_to_end(&mut bytes)?;
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > limit {
        return Err(too_large());
    }
    Ok(Some((bytes, meta)))
}

/// The first `count` bytes of the file at `path`, fewer when it is shorter,
/// with what the system says of it. As [`read`] otherwise, whatever the
/// file's size.
pub(super) fn head(path: &Path, count: u64) -> io::Result<Option<(Vec<u8>, Metadata)>> {
    let Some((file, meta)) = open(path)? else {
        return Ok(None);
    };
    let mut bytes = Vec::new();
    file.take(count).read_to_end(&mut bytes)?;
    Ok(Some((bytes, meta)))
}

/// The regular file at `path`, open for reading, with what the system says
/// of it through the handle. `None` when there is no such file. An error
/// when it can't be opened, or isn't a regular file.
pub(super) fn open(path: &Path) -> io::Result<Option<(File, Metadata)>> {
    match std::fs::metadata(path) {
        Ok(meta) if meta.is_file() => {}
        Ok(_) => return Err(not_regular()),
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    }
    let mut options = OpenOptions::new();
    options.read(true);
    // On Unix a pipe put there since opens at once this way, to be refused
    // below; a regular file reads as it would anyway.
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK);
    }
    let file = match options.open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(not_regular());
    }
    Ok(Some((file, meta)))
}

/// Why a file that is no regular file isn't read.
fn not_regular() -> io::Error {
    io::Error::new(ErrorKind::InvalidInput, "it isn't a regular file")
}

/// Why a file larger than its limit isn't read.
fn too_large() -> io::Error {
    io::Error::new(ErrorKind::FileTooLarge, "it is larger than this reads")
}
