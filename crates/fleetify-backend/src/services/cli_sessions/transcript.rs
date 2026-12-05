//! Reading a Claude Code transcript (`<id>.jsonl`): the messages of its
//! conversation, and the lines added since a cursor.
//!
//! A transcript is append-only JSON lines. The lines that carry a `uuid` are
//! the conversation's entries, in the order they happened: prompts, replies,
//! tool calls and their results, and what the CLI attaches between them.
//! Every line without a `uuid` is a record the CLI keeps for itself.
//!
//! The conversation is those entries in file order, minus the turns the user
//! went back on. When the user rewinds, or sends a prompt again, the CLI
//! leaves the abandoned turns in the file and writes the new prompt with the
//! `parentUuid` of the entry it restarts from. That is the one case read out
//! of `parentUuid` here. It is not followed for anything else, because it
//! does not describe one straight chain: the results of tool calls that ran
//! in parallel each hang off their own call, and a compaction boundary has no
//! parent at all.
//!
//! Everything here reads the file synchronously: call it from a blocking
//! task.
//!
//! For the mirror ([`rebuild`], [`read_since`], [`end_cursor`]), a
//! transcript that isn't there is no error: it reads as missing. Any other
//! failure to read it is one, and comes back as it is.

use std::collections::HashMap;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;

use serde_json::Value;

use crate::services::claude_history::{parse_line, HistoryMessage};

/// How much of a transcript's end [`end_cursor`] scans before it reads the
/// whole file.
const TAIL_BYTES: u64 = 256 * 1024;

/// How far a transcript has been read.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Cursor {
    /// Bytes read so far. It always sits just after a newline, or at 0.
    pub offset: u64,
    /// `uuid` of the last chain entry before `offset`, if there is one.
    pub leaf: Option<String>,
}

/// What [`read_since`] found after a cursor.
#[derive(Debug, Clone, PartialEq)]
pub enum ReadOutcome {
    /// The new lines continue the conversation. `messages` are the ones they
    /// add, oldest first, and `cursor` is where to read from next time.
    Appended {
        messages: Vec<HistoryMessage>,
        cursor: Cursor,
    },
    /// The new lines go back on something read earlier (a rewind, a prompt
    /// sent again), or this is not the file the cursor was taken from: it is
    /// shorter, or the cursor does not sit after a newline in it. Call
    /// [`rebuild`].
    Rebuild,
    /// The file is missing.
    Missing,
}

/// What the keep rule needs to know about a chain entry.
struct Entry {
    uuid: String,
    /// `parentUuid`, when it names an entry. A compaction boundary has none.
    /// Its `logicalParentUuid` is not read: the boundary continues the
    /// conversation whatever that names.
    parent: Option<String>,
    /// See [`is_prompt_bearing`].
    prompt_bearing: bool,
}

impl Entry {
    /// The keep rule. Every entry continues the conversation, except a
    /// prompt-bearing one that hangs off an entry other than the last kept
    /// one: there the user went back and started again.
    ///
    /// Only prompt-bearing entries count, because the others hang off
    /// earlier entries all the time: a tool result off its own call, an
    /// attachment off whatever it belongs to.
    fn is_branch(&self, last_kept: Option<&str>) -> bool {
        self.prompt_bearing && self.parent.is_some() && self.parent.as_deref() != last_kept
    }
}

/// A parsed line as a chain entry. `None` when it is not one: it has no
/// `uuid`, or it belongs to a subagent's sidechain.
fn entry(d: &Value) -> Option<Entry> {
    let uuid = d.get("uuid")?.as_str()?;
    if d.get("isSidechain").and_then(Value::as_bool) == Some(true) {
        return None;
    }
    let parent = d.get("parentUuid").and_then(Value::as_str);
    Some(Entry {
        uuid: uuid.to_string(),
        parent: parent.map(str::to_string),
        prompt_bearing: is_prompt_bearing(d),
    })
}

/// Whether the line is a `user` or `assistant` entry that holds more than
/// tool calls and tool results: a prompt, a reply, thinking. Content given as
/// a plain string is text.
fn is_prompt_bearing(d: &Value) -> bool {
    if !matches!(
        d.get("type").and_then(Value::as_str),
        Some("user" | "assistant")
    ) {
        return false;
    }
    match d.get("message").and_then(|message| message.get("content")) {
        Some(Value::String(_)) => true,
        Some(Value::Array(blocks)) => blocks.iter().any(|block| {
            !matches!(
                block.get("type").and_then(Value::as_str),
                Some("tool_use" | "tool_result")
            )
        }),
        _ => false,
    }
}

/// The part of `bytes` made of complete lines: everything through the last
/// newline. The CLI may be in the middle of writing what comes after it.
fn complete_lines(bytes: &[u8]) -> &[u8] {
    let end = bytes
        .iter()
        .rposition(|&b| b == b'\n')
        .map_or(0, |last| last + 1);
    &bytes[..end]
}

fn lines(bytes: &[u8]) -> impl DoubleEndedIterator<Item = &[u8]> {
    bytes.split(|&b| b == b'\n')
}

fn parse(line: &[u8]) -> Option<Value> {
    serde_json::from_slice(line).ok()
}

/// What opening or reading a file gave, with a file that isn't there as
/// `None` instead of an error.
fn unless_missing<T>(result: io::Result<T>) -> io::Result<Option<T>> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// The file's bytes from `offset` to its end.
fn read_from(file: &mut File, offset: u64) -> io::Result<Vec<u8>> {
    file.seek(SeekFrom::Start(offset))?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// `uuid` of the last chain entry among complete lines.
fn last_leaf(bytes: &[u8]) -> Option<String> {
    lines(bytes)
        .rev()
        .find_map(|line| entry(&parse(line)?))
        .map(|entry| entry.uuid)
}

/// An entry [`rebuild`] has kept so far.
struct Kept<'a> {
    uuid: String,
    /// Its line. The parsed value is not held: a transcript runs to tens of
    /// megabytes, and every line parsed at once would take several times
    /// that.
    line: &'a [u8],
    /// How many prompt-bearing entries are kept up to and including this one.
    prompts: usize,
}

/// Read the whole transcript: the messages of its conversation, oldest first,
/// and the cursor at its end. `None` means the file is missing.
pub fn rebuild(path: &Path) -> io::Result<Option<(Vec<HistoryMessage>, Cursor)>> {
    let Some(bytes) = unless_missing(std::fs::read(path))? else {
        return Ok(None);
    };
    let bytes = complete_lines(&bytes);

    let mut kept: Vec<Kept> = Vec::new();
    // Where each uuid was last kept. A cut leaves stale positions behind, so
    // a position counts only while that entry still sits there.
    let mut position: HashMap<String, usize> = HashMap::new();
    for line in lines(bytes) {
        let Some(entry) = parse(line).as_ref().and_then(entry) else {
            continue;
        };
        if entry.is_branch(kept.last().map(|last| last.uuid.as_str())) {
            // The user went back to the entry's parent: drop the turns after
            // it. Two cases drop nothing, and the entry simply continues.
            // The parent is not among the kept entries, so there is nowhere
            // to go back to. Or only tool traffic follows the parent, so
            // there is no turn to drop.
            let parent = entry
                .parent
                .as_ref()
                .and_then(|uuid| position.get(uuid).copied())
                .filter(|&at| kept.get(at).map(|k| &k.uuid) == entry.parent.as_ref());
            if let Some(at) = parent {
                if kept.last().map_or(0, |last| last.prompts) > kept[at].prompts {
                    kept.truncate(at + 1);
                }
            }
        }
        let prompts = kept.last().map_or(0, |last| last.prompts);
        position.insert(entry.uuid.clone(), kept.len());
        kept.push(Kept {
            uuid: entry.uuid,
            line,
            prompts: prompts + usize::from(entry.prompt_bearing),
        });
    }

    let messages = kept
        .iter()
        .filter_map(|kept| parse_line(&parse(kept.line)?))
        .collect();
    let cursor = Cursor {
        offset: bytes.len() as u64,
        leaf: kept.last().map(|last| last.uuid.clone()),
    };
    Ok(Some((messages, cursor)))
}

/// Read the complete lines after `cursor`. A line the CLI is still writing
/// stays for the next call.
pub fn read_since(path: &Path, cursor: &Cursor) -> io::Result<ReadOutcome> {
    let Some(mut file) = unless_missing(File::open(path))? else {
        return Ok(ReadOutcome::Missing);
    };
    let len = file.metadata()?.len();
    if len < cursor.offset {
        return Ok(ReadOutcome::Rebuild);
    }
    // A cursor sits just after a newline. Read that byte too: if it is not
    // a newline, this is not the file the cursor was taken from.
    let before = usize::from(cursor.offset > 0);
    let bytes = read_from(&mut file, cursor.offset - before as u64)?;
    if before == 1 && bytes.first() != Some(&b'\n') {
        return Ok(ReadOutcome::Rebuild);
    }
    let bytes = complete_lines(&bytes[before..]);

    let mut leaf = cursor.leaf.clone();
    let mut messages = Vec::new();
    for line in lines(bytes) {
        let Some(d) = parse(line) else {
            continue;
        };
        let Some(entry) = entry(&d) else {
            continue;
        };
        // What a branch drops lies before the cursor, out of reach here.
        if entry.is_branch(leaf.as_deref()) {
            return Ok(ReadOutcome::Rebuild);
        }
        leaf = Some(entry.uuid);
        messages.extend(parse_line(&d));
    }
    Ok(ReadOutcome::Appended {
        messages,
        cursor: Cursor {
            offset: cursor.offset + bytes.len() as u64,
            leaf,
        },
    })
}

/// The cursor at the transcript's end, without its messages: the cursor
/// [`rebuild`] would return. `None` means the file is missing.
pub fn end_cursor(path: &Path) -> io::Result<Option<Cursor>> {
    let Some(mut file) = unless_missing(File::open(path))? else {
        return Ok(None);
    };
    let len = file.metadata()?.len();

    // The newest chain entry is almost always near the end.
    let start = len.saturating_sub(TAIL_BYTES);
    if start > 0 {
        let tail = read_from(&mut file, start)?;
        // The tail starts inside a line. Skip to the first whole one.
        if let Some(first) = tail.iter().position(|&b| b == b'\n') {
            let skipped = first + 1;
            let bytes = complete_lines(&tail[skipped..]);
            if let Some(leaf) = last_leaf(bytes) {
                return Ok(Some(Cursor {
                    offset: start + (skipped + bytes.len()) as u64,
                    leaf: Some(leaf),
                }));
            }
        }
    }

    let bytes = read_from(&mut file, 0)?;
    let bytes = complete_lines(&bytes);
    Ok(Some(Cursor {
        offset: bytes.len() as u64,
        leaf: last_leaf(bytes),
    }))
}

/// How the CLI that wrote the newest entry of a transcript was started: the
/// `entrypoint` of the newest chain entry that carries one. `None` when no
/// entry does, or the file is missing or unreadable.
///
/// Claude Code stamps it on the entries it writes: `cli` for a session
/// someone runs in a terminal, `sdk-cli` for a print-mode or SDK run
/// (`claude -p`, a script, another tool). One conversation can hold both:
/// whoever continues it stamps what they add, so the newest stamp says who
/// has it now.
pub fn newest_entrypoint(path: &Path) -> Option<String> {
    let mut file = File::open(path).ok()?;
    let len = file.metadata().ok()?.len();

    // As in `end_cursor`: the newest entry is almost always near the end,
    // and the tail starts inside a line.
    let start = len.saturating_sub(TAIL_BYTES);
    if start > 0 {
        let tail = read_from(&mut file, start).ok()?;
        if let Some(first) = tail.iter().position(|&b| b == b'\n') {
            let found = last_entrypoint(complete_lines(&tail[first + 1..]));
            if found.is_some() {
                return found;
            }
        }
    }

    let bytes = read_from(&mut file, 0).ok()?;
    last_entrypoint(complete_lines(&bytes))
}

/// `entrypoint` of the last chain entry among complete lines that carries
/// one as a string.
fn last_entrypoint(bytes: &[u8]) -> Option<String> {
    const KEY: &[u8] = b"\"entrypoint\"";
    lines(bytes).rev().find_map(|line| {
        // A line runs to megabytes, so only one that names the key is
        // parsed.
        if !line.windows(KEY.len()).any(|window| window == KEY) {
            return None;
        }
        let d = parse(line)?;
        entry(&d)?;
        d.get("entrypoint")?.as_str().map(str::to_string)
    })
}

#[cfg(test)]
mod tests;
