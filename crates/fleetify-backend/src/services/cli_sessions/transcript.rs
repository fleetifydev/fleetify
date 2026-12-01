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
mod tests {
    use super::*;
    use serde_json::{json, Value};
    use std::io::Write;
    use std::path::PathBuf;

    const SESSION: &str = "5f0c3c0e-6d7b-4a53-9a51-0d2f2f6f1b11";

    /// One transcript line in the key shape Claude Code writes, without its
    /// newline. A user line carries its content as a string, an assistant
    /// line as blocks.
    fn line(uuid: &str, parent: Option<&str>, kind: &str, text: &str) -> String {
        let content = if kind == "assistant" {
            json!([{"type": "text", "text": text}])
        } else {
            json!(text)
        };
        json!({
            "type": kind,
            "uuid": uuid,
            "parentUuid": parent,
            "isSidechain": false,
            "timestamp": "2026-11-27T10:00:00.000Z",
            "message": {"role": kind, "content": content},
        })
        .to_string()
    }

    /// `line` with one more top-level key.
    fn with(line: &str, key: &str, value: Value) -> String {
        let mut entry: Value = serde_json::from_str(line).unwrap();
        entry[key] = value;
        entry.to_string()
    }

    /// `line` with other message content.
    fn with_content(line: &str, content: Value) -> String {
        let mut entry: Value = serde_json::from_str(line).unwrap();
        entry["message"]["content"] = content;
        entry.to_string()
    }

    /// An assistant entry that only calls a tool.
    fn tool_use(uuid: &str, parent: Option<&str>) -> String {
        let call =
            json!({"type": "tool_use", "id": format!("toolu_{uuid}"), "name": "Bash", "input": {}});
        with_content(&line(uuid, parent, "assistant", ""), json!([call]))
    }

    /// A user entry that only carries the result of the call made in entry
    /// `call`. As in a real transcript, that entry is its parent.
    fn tool_result(uuid: &str, call: &str) -> String {
        let result = json!({"type": "tool_result", "tool_use_id": format!("toolu_{call}"), "content": "done"});
        with_content(&line(uuid, Some(call), "user", ""), json!([result]))
    }

    /// A chain entry that is no message, like the `attachment` lines between
    /// the turns of a real transcript.
    fn attachment(uuid: &str, parent: Option<&str>) -> String {
        json!({
            "type": "attachment",
            "uuid": uuid,
            "parentUuid": parent,
            "isSidechain": false,
            "timestamp": "2026-11-27T10:00:00.000Z",
            "attachment": {"type": "date"},
        })
        .to_string()
    }

    /// Another chain entry that is no message: what the CLI notes for itself.
    fn system(uuid: &str, parent: Option<&str>) -> String {
        json!({
            "type": "system",
            "subtype": "turn_duration",
            "uuid": uuid,
            "parentUuid": parent,
            "isSidechain": false,
            "timestamp": "2026-11-27T10:00:00.000Z",
        })
        .to_string()
    }

    /// A line outside the conversation tree: it has no `uuid`.
    fn record(kind: &str) -> String {
        json!({"type": kind, "sessionId": SESSION}).to_string()
    }

    /// A transcript file in a temp dir of its own.
    struct Transcript {
        _dir: tempfile::TempDir,
        path: PathBuf,
    }

    impl Transcript {
        /// A transcript holding `lines`, each ended by a newline.
        fn new(lines: &[String]) -> Self {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join(format!("{SESSION}.jsonl"));
            std::fs::write(&path, "").unwrap();
            let transcript = Self { _dir: dir, path };
            for line in lines {
                transcript.append(&format!("{line}\n"));
            }
            transcript
        }

        /// Appends `raw` as it is, so the caller decides whether the last
        /// line is complete.
        fn append(&self, raw: &str) {
            std::fs::OpenOptions::new()
                .append(true)
                .open(&self.path)
                .unwrap()
                .write_all(raw.as_bytes())
                .unwrap();
        }

        fn len(&self) -> u64 {
            std::fs::metadata(&self.path).unwrap().len()
        }
    }

    fn ids(messages: &[HistoryMessage]) -> Vec<&str> {
        messages.iter().map(|m| m.id.as_str()).collect()
    }

    fn cursor(offset: u64, leaf: &str) -> Cursor {
        Cursor {
            offset,
            leaf: Some(leaf.to_string()),
        }
    }

    fn appended(outcome: ReadOutcome) -> (Vec<HistoryMessage>, Cursor) {
        match outcome {
            ReadOutcome::Appended { messages, cursor } => (messages, cursor),
            other => panic!("expected Appended, got {other:?}"),
        }
    }

    // The functions under test, for a transcript that reads: an I/O error
    // fails the test. A missing file is still no error. The tests of what an
    // I/O error does call `super::` directly.

    fn rebuild(path: &Path) -> Option<(Vec<HistoryMessage>, Cursor)> {
        super::rebuild(path).expect("the transcript reads")
    }

    fn read_since(path: &Path, cursor: &Cursor) -> ReadOutcome {
        super::read_since(path, cursor).expect("the transcript reads")
    }

    fn end_cursor(path: &Path) -> Option<Cursor> {
        super::end_cursor(path).expect("the transcript reads")
    }

    /// A→B, the transcript most tests start from.
    fn a_then_b() -> Transcript {
        Transcript::new(&[
            line("A", None, "user", "first prompt"),
            line("B", Some("A"), "assistant", "first answer"),
        ])
    }

    /// The ids of the messages `read_since` gives when `lines` arrive one at
    /// a time, starting from an empty cursor. Panics if a line is not simply
    /// appended.
    fn ids_read_line_by_line(lines: &[String]) -> Vec<String> {
        let t = Transcript::new(&[]);
        let mut at = Cursor::default();
        let mut seen = Vec::new();
        for line in lines {
            t.append(&format!("{line}\n"));
            let (messages, next) = appended(read_since(&t.path, &at));
            seen.extend(messages.into_iter().map(|m| m.id));
            at = next;
        }
        seen
    }

    /// Whether `read_since` takes `entry`, written after A→B, as a branch.
    fn branches(entry: String) -> bool {
        let t = a_then_b();
        let (_, at) = rebuild(&t.path).unwrap();
        t.append(&format!("{entry}\n"));
        read_since(&t.path, &at) == ReadOutcome::Rebuild
    }

    #[test]
    fn rebuild_follows_the_newest_leaf() {
        // A→B→C, then a rewind to A: D takes B's place.
        let t = Transcript::new(&[
            line("A", None, "user", "first prompt"),
            line("B", Some("A"), "assistant", "first answer"),
            line("C", Some("B"), "user", "second prompt"),
            line("D", Some("A"), "assistant", "another answer"),
        ]);

        let (messages, end) = rebuild(&t.path).unwrap();

        assert_eq!(ids(&messages), ["A", "D"]);
        assert_eq!(end, cursor(t.len(), "D"));
        // The messages come out in Fleet's shape.
        assert_eq!(messages[0].role, "user");
        assert_eq!(
            messages[0].content,
            [json!({"type": "text", "text": "first prompt"})]
        );
        assert_eq!(messages[1].role, "assistant");
        assert_eq!(
            messages[1].content,
            [json!({"type": "text", "text": "another answer"})]
        );
    }

    #[test]
    fn rebuild_crosses_compaction_via_logical_parent() {
        let t = Transcript::new(&[
            line("A", None, "user", "prompt"),
            line("B", Some("A"), "assistant", "answer"),
            with(
                &line("C", None, "user", "summary of the conversation so far"),
                "logicalParentUuid",
                json!("B"),
            ),
        ]);

        let (messages, end) = rebuild(&t.path).unwrap();

        assert_eq!(ids(&messages), ["A", "B", "C"]);
        assert_eq!(end.leaf.as_deref(), Some("C"));
    }

    #[test]
    fn rebuild_ignores_lines_without_uuid_and_sidechains() {
        let t = Transcript::new(&[
            record("mode"),
            line("A", None, "user", "prompt"),
            json!({"type": "ai-title", "aiTitle": "A title", "sessionId": SESSION}).to_string(),
            json!({"type": "file-history-snapshot", "messageId": "A", "snapshot": {}}).to_string(),
            line("B", Some("A"), "assistant", "answer"),
            with(
                &line("S", Some("B"), "user", "a subagent's prompt"),
                "isSidechain",
                json!(true),
            ),
        ]);

        let (messages, end) = rebuild(&t.path).unwrap();

        assert_eq!(ids(&messages), ["A", "B"]);
        // The sidechain line is read past, and it is not the leaf.
        assert_eq!(end, cursor(t.len(), "B"));
    }

    #[test]
    fn rebuild_lists_no_message_for_entries_that_are_not_one() {
        let t = Transcript::new(&[
            line("A", None, "user", "prompt"),
            attachment("X", Some("A")),
            line("B", Some("X"), "assistant", "answer"),
            attachment("Y", Some("B")),
        ]);

        let (messages, end) = rebuild(&t.path).unwrap();

        assert_eq!(ids(&messages), ["A", "B"]);
        assert_eq!(end.leaf.as_deref(), Some("Y"));
    }

    #[test]
    fn rebuild_keeps_an_entry_whose_parent_is_not_in_the_file() {
        // C's parent can't be found, so there is nowhere to go back to.
        let t = Transcript::new(&[
            line("A", None, "user", "prompt"),
            line("B", Some("A"), "assistant", "answer"),
            line("C", Some("in-another-file"), "user", "next prompt"),
        ]);

        let (messages, end) = rebuild(&t.path).unwrap();

        assert_eq!(ids(&messages), ["A", "B", "C"]);
        assert_eq!(end.leaf.as_deref(), Some("C"));
    }

    #[test]
    fn a_parent_loop_does_not_hang() {
        // X and Y name each other as parent.
        let t = Transcript::new(&[
            line("X", Some("Y"), "user", "prompt"),
            line("Y", Some("X"), "assistant", "answer"),
            line("Z", Some("Y"), "user", "next prompt"),
        ]);

        let (messages, end) = rebuild(&t.path).unwrap();

        assert_eq!(ids(&messages), ["X", "Y", "Z"]);
        assert_eq!(end.leaf.as_deref(), Some("Z"));
    }

    #[test]
    fn compaction_with_an_unknown_logical_parent_keeps_earlier_history() {
        let t = a_then_b();
        let (_, before) = rebuild(&t.path).unwrap();
        t.append(&format!(
            "{}\n",
            with(
                &line("C", None, "user", "summary of the conversation so far"),
                "logicalParentUuid",
                json!("zzz"),
            )
        ));

        let (messages, end) = rebuild(&t.path).unwrap();
        assert_eq!(ids(&messages), ["A", "B", "C"]);
        assert_eq!(end, cursor(t.len(), "C"));

        let (messages, end) = appended(read_since(&t.path, &before));
        assert_eq!(ids(&messages), ["C"]);
        assert_eq!(end, cursor(t.len(), "C"));
    }

    #[test]
    fn parallel_tool_calls_stay_in_the_conversation() {
        // Two calls in one turn. Each result hangs off its own call, so R1's
        // parent is not the entry before it.
        let lines = [
            line("U", None, "user", "prompt"),
            tool_use("A1", Some("U")),
            tool_use("A2", Some("A1")),
            tool_result("R1", "A1"),
            tool_result("R2", "A2"),
            line("N", Some("R2"), "assistant", "answer"),
        ];
        let t = Transcript::new(&lines);

        let (messages, end) = rebuild(&t.path).unwrap();

        assert_eq!(ids(&messages), ["U", "A1", "A2", "R1", "R2", "N"]);
        assert_eq!(end, cursor(t.len(), "N"));
        assert_eq!(
            ids_read_line_by_line(&lines),
            ["U", "A1", "A2", "R1", "R2", "N"]
        );
    }

    #[test]
    fn tool_results_out_of_order_are_not_a_rewind() {
        let lines = [
            line("U", None, "user", "prompt"),
            tool_use("A1", Some("U")),
            tool_use("A2", Some("A1")),
            tool_result("R2", "A2"),
            tool_result("R1", "A1"),
            line("N", Some("R1"), "assistant", "answer"),
        ];
        let t = Transcript::new(&lines);

        let (messages, end) = rebuild(&t.path).unwrap();

        assert_eq!(ids(&messages), ["U", "A1", "A2", "R2", "R1", "N"]);
        assert_eq!(end, cursor(t.len(), "N"));
        assert_eq!(
            ids_read_line_by_line(&lines),
            ["U", "A1", "A2", "R2", "R1", "N"]
        );
    }

    #[test]
    fn a_reply_after_trailing_tool_results_cuts_nothing() {
        // The reply hangs off R2, and R1 was written after R2. Between the
        // reply and its parent there is only a tool result, not a turn the
        // user went back on.
        let lines = [
            line("U", None, "user", "prompt"),
            tool_use("A1", Some("U")),
            tool_use("A2", Some("A1")),
            tool_result("R2", "A2"),
            tool_result("R1", "A1"),
        ];
        let t = Transcript::new(&lines);
        let (_, before) = rebuild(&t.path).unwrap();
        t.append(&format!(
            "{}\n",
            line("N", Some("R2"), "assistant", "answer")
        ));

        // Without the lines before the cursor there is no telling, so
        // `read_since` asks for the whole file.
        assert_eq!(read_since(&t.path, &before), ReadOutcome::Rebuild);
        let (messages, _) = rebuild(&t.path).unwrap();
        assert_eq!(ids(&messages), ["U", "A1", "A2", "R2", "R1", "N"]);
    }

    #[test]
    fn rewind_after_parallel_tool_calls_truncates_only_the_abandoned_branch() {
        // A→B, then a turn with parallel tool calls (C to D). The user goes
        // back to B and asks E instead.
        let t = Transcript::new(&[
            line("A", None, "user", "first prompt"),
            line("B", Some("A"), "assistant", "first answer"),
            line("C", Some("B"), "user", "second prompt"),
            tool_use("T1", Some("C")),
            tool_use("T2", Some("T1")),
            tool_result("R1", "T1"),
            tool_result("R2", "T2"),
            line("D", Some("R2"), "assistant", "second answer"),
            line("E", Some("B"), "user", "another second prompt"),
        ]);

        let (messages, end) = rebuild(&t.path).unwrap();

        assert_eq!(ids(&messages), ["A", "B", "E"]);
        assert_eq!(end, cursor(t.len(), "E"));
    }

    #[test]
    fn an_entry_hanging_off_a_cut_branch_cuts_nothing_more() {
        // A→B→C, a rewind to A (D→E), then F names B, which that rewind cut.
        let t = Transcript::new(&[
            line("A", None, "user", "first prompt"),
            line("B", Some("A"), "assistant", "first answer"),
            line("C", Some("B"), "user", "second prompt"),
            line("D", Some("A"), "user", "another first prompt"),
            line("E", Some("D"), "assistant", "another first answer"),
            line("F", Some("B"), "user", "a prompt after a cut answer"),
        ]);

        let (messages, end) = rebuild(&t.path).unwrap();

        assert_eq!(ids(&messages), ["A", "D", "E", "F"]);
        assert_eq!(end.leaf.as_deref(), Some("F"));
    }

    #[test]
    fn an_unanswered_prompt_dropped_by_the_cli_is_cut() {
        // The shape of two real transcripts. C is a prompt nothing answered.
        // The user then ran a local command, and the CLI recorded its first
        // line, X, as hanging off B: for the CLI, C is out of the
        // conversation. No message is shown for X or L, and X still goes
        // back on C.
        let t = Transcript::new(&[
            line("A", None, "user", "first prompt"),
            line("B", Some("A"), "assistant", "first answer"),
            line("C", Some("B"), "user", "a prompt nothing answered"),
        ]);
        let (_, after_c) = rebuild(&t.path).unwrap();
        let caveat =
            "<local-command-caveat>What follows came from a local command.</local-command-caveat>";
        t.append(&format!("{}\n", line("X", Some("B"), "user", caveat)));

        assert_eq!(read_since(&t.path, &after_c), ReadOutcome::Rebuild);

        let output = "<local-command-stdout>done</local-command-stdout>";
        t.append(&format!("{}\n", line("L", Some("X"), "user", output)));
        t.append(&format!(
            "{}\n",
            line("E", Some("L"), "user", "the prompt, sent again")
        ));

        let (messages, end) = rebuild(&t.path).unwrap();

        assert_eq!(ids(&messages), ["A", "B", "E"]);
        assert_eq!(end, cursor(t.len(), "E"));
    }

    /// What the CLI writes for itself as a `user` entry: the summary a
    /// compaction leaves, and a note for the model. The chat shows no
    /// message for either. They are chain entries all the same, and the
    /// keep rule reads them as before, by their content (R13): what is
    /// shown and what continues the conversation are two questions.
    #[test]
    fn an_entry_the_cli_wrote_for_itself_shows_no_message_and_stays_in_the_chain() {
        let summary = with(
            &line("S", None, "user", "This session is being continued."),
            "isCompactSummary",
            json!(true),
        );
        let note = with(
            &line("M", Some("S"), "user", "a note for the model"),
            "isMeta",
            json!(true),
        );
        let lines = [
            line("A", None, "user", "first prompt"),
            line("B", Some("A"), "assistant", "first answer"),
            summary,
            note,
            line("C", Some("M"), "user", "the next prompt"),
        ];
        let t = Transcript::new(&lines);

        let (messages, end) = rebuild(&t.path).unwrap();

        assert_eq!(ids(&messages), ["A", "B", "C"]);
        assert_eq!(end, cursor(t.len(), "C"));
        assert_eq!(ids_read_line_by_line(&lines), ["A", "B", "C"]);

        // The leaf moves over them, so the next read starts after them.
        let t = Transcript::new(&lines[..4]);
        let (messages, end) = rebuild(&t.path).unwrap();
        assert_eq!(ids(&messages), ["A", "B"]);
        assert_eq!(end, cursor(t.len(), "M"));

        // One that goes back on an earlier entry is a branch, as any entry
        // with a prompt's content is.
        for flag in ["isMeta", "isCompactSummary"] {
            let entry = with(&line("C", Some("A"), "user", "a note"), flag, json!(true));
            assert!(branches(entry), "{flag}");
        }
    }

    #[test]
    fn only_an_entry_with_more_than_tool_blocks_can_branch() {
        let thinking = json!([{"type": "thinking", "thinking": "let me see"}]);
        let result_and_text = json!([
            {"type": "tool_result", "tool_use_id": "toolu_A", "content": "done"},
            {"type": "text", "text": "and a note"},
        ]);

        // Each entry hangs off A while the last entry is B.
        assert!(branches(line("C", Some("A"), "user", "a prompt")));
        assert!(branches(line("C", Some("A"), "assistant", "a reply")));
        assert!(branches(with_content(
            &line("C", Some("A"), "assistant", ""),
            thinking
        )));
        assert!(branches(with_content(
            &line("C", Some("A"), "user", ""),
            result_and_text
        )));

        assert!(!branches(tool_use("C", Some("A"))));
        assert!(!branches(tool_result("C", "A")));
        assert!(!branches(attachment("C", Some("A"))));
        assert!(!branches(system("C", Some("A"))));
        assert!(!branches(with_content(
            &line("C", Some("A"), "assistant", ""),
            json!([])
        )));
    }

    #[test]
    fn rebuild_leaves_out_a_partial_last_line() {
        let t = a_then_b();
        let complete = t.len();
        let c = line("C", Some("B"), "user", "second prompt");
        t.append(&c[..c.len() / 2]);

        let (messages, end) = rebuild(&t.path).unwrap();

        assert_eq!(ids(&messages), ["A", "B"]);
        assert_eq!(end, cursor(complete, "B"));
    }

    #[test]
    fn rebuild_reports_missing_file() {
        let t = a_then_b();
        std::fs::remove_file(&t.path).unwrap();

        assert_eq!(rebuild(&t.path), None);
    }

    /// A transcript that is there and can't be read is not a missing one:
    /// each read gives the error. Here a folder stands where the file
    /// should be.
    #[test]
    fn a_transcript_that_cant_be_read_is_an_error() {
        let dir = tempfile::tempdir().unwrap();

        assert!(super::rebuild(dir.path()).is_err());
        assert!(super::read_since(dir.path(), &Cursor::default()).is_err());
        assert!(super::end_cursor(dir.path()).is_err());
    }

    #[test]
    fn read_since_appends_linear_entries() {
        let t = a_then_b();
        let (_, start) = rebuild(&t.path).unwrap();
        t.append(&format!(
            "{}\n",
            line("C", Some("B"), "user", "next prompt")
        ));

        let (messages, end) = appended(read_since(&t.path, &start));

        assert_eq!(ids(&messages), ["C"]);
        assert_eq!(
            messages[0].content,
            [json!({"type": "text", "text": "next prompt"})]
        );
        assert_eq!(end, cursor(t.len(), "C"));
    }

    #[test]
    fn read_since_starts_a_chain_from_an_empty_cursor() {
        let t = a_then_b();

        let (messages, end) = appended(read_since(&t.path, &Cursor::default()));

        assert_eq!(ids(&messages), ["A", "B"]);
        assert_eq!(end, cursor(t.len(), "B"));
    }

    #[test]
    fn read_since_leaves_partial_line_for_next_time() {
        let t = a_then_b();
        let (_, start) = rebuild(&t.path).unwrap();
        let c = format!("{}\n", line("C", Some("B"), "user", "next prompt"));
        let (c_head, c_tail) = c.split_at(c.len() / 2);
        let d = format!("{}\n", line("D", Some("C"), "assistant", "next answer"));
        let (d_head, d_tail) = d.split_at(d.len() / 2);

        // Half a line: nothing to take yet.
        t.append(c_head);
        let (messages, same) = appended(read_since(&t.path, &start));
        assert!(messages.is_empty());
        assert_eq!(same, start);

        // C is complete now, and D is half written: only C is taken.
        t.append(c_tail);
        let after_c = t.len();
        t.append(d_head);
        let (messages, at_c) = appended(read_since(&t.path, &same));
        assert_eq!(ids(&messages), ["C"]);
        assert_eq!(at_c, cursor(after_c, "C"));

        t.append(d_tail);
        let (messages, at_d) = appended(read_since(&t.path, &at_c));
        assert_eq!(ids(&messages), ["D"]);
        assert_eq!(at_d, cursor(t.len(), "D"));
    }

    #[test]
    fn read_since_reads_past_lines_that_are_not_chain_entries() {
        let t = a_then_b();
        let (_, start) = rebuild(&t.path).unwrap();
        t.append(&format!("{}\n", record("last-prompt")));
        t.append("not json at all\n");
        t.append(&format!(
            "{}\n",
            with(
                &line("S", Some("A"), "user", "a subagent's prompt"),
                "isSidechain",
                json!(true),
            )
        ));

        let (messages, end) = appended(read_since(&t.path, &start));

        assert!(messages.is_empty());
        assert_eq!(end, cursor(t.len(), "B"));
    }

    #[test]
    fn read_since_moves_the_leaf_over_entries_that_are_not_messages() {
        let t = a_then_b();
        let (_, start) = rebuild(&t.path).unwrap();
        t.append(&format!("{}\n", attachment("X", Some("B"))));
        t.append(&format!(
            "{}\n",
            line("C", Some("X"), "user", "next prompt")
        ));

        let (messages, end) = appended(read_since(&t.path, &start));

        assert_eq!(ids(&messages), ["C"]);
        assert_eq!(end, cursor(t.len(), "C"));
    }

    #[test]
    fn read_since_appends_a_compaction_boundary_that_continues_the_leaf() {
        let t = a_then_b();
        let (_, start) = rebuild(&t.path).unwrap();
        t.append(&format!(
            "{}\n",
            with(
                &line("C", None, "user", "summary of the conversation so far"),
                "logicalParentUuid",
                json!("B"),
            )
        ));

        let (messages, end) = appended(read_since(&t.path, &start));

        assert_eq!(ids(&messages), ["C"]);
        assert_eq!(end, cursor(t.len(), "C"));
    }

    #[test]
    fn read_since_rebuilds_on_rewind() {
        let t = Transcript::new(&[
            line("A", None, "user", "first prompt"),
            line("B", Some("A"), "assistant", "first answer"),
            line("C", Some("B"), "user", "second prompt"),
        ]);
        let (_, start) = rebuild(&t.path).unwrap();
        t.append(&format!(
            "{}\n",
            line("D", Some("A"), "user", "another first prompt")
        ));

        assert_eq!(read_since(&t.path, &start), ReadOutcome::Rebuild);
    }

    #[test]
    fn read_since_appends_an_entry_without_a_parent() {
        // No parent and no logical parent. Nothing says the user went back.
        let t = a_then_b();
        let (_, start) = rebuild(&t.path).unwrap();
        t.append(&format!("{}\n", line("C", None, "user", "next prompt")));

        let (messages, end) = appended(read_since(&t.path, &start));

        assert_eq!(ids(&messages), ["C"]);
        assert_eq!(end, cursor(t.len(), "C"));
    }

    #[test]
    fn read_since_rebuilds_when_file_shrinks() {
        let t = a_then_b();
        assert!(t.len() < 10_000);

        assert_eq!(
            read_since(&t.path, &cursor(10_000, "B")),
            ReadOutcome::Rebuild
        );
    }

    #[test]
    fn read_since_rebuilds_when_the_file_was_replaced() {
        let t = a_then_b();
        let (_, start) = rebuild(&t.path).unwrap();

        // Another, longer conversation takes the file's place. The cursor
        // lands inside its first line, and what follows that line would pass
        // for a continuation: an attachment, then a reply hanging off it.
        let replacement = [
            line("X", None, "user", &"another prompt ".repeat(100)),
            attachment("Y", Some("X")),
            line("Z", Some("Y"), "assistant", "another answer"),
        ];
        std::fs::write(&t.path, replacement.join("\n") + "\n").unwrap();
        let bytes = std::fs::read(&t.path).unwrap();
        assert!(bytes.len() as u64 > start.offset);
        assert_ne!(bytes[start.offset as usize - 1], b'\n');

        assert_eq!(read_since(&t.path, &start), ReadOutcome::Rebuild);
    }

    #[test]
    fn read_since_reports_missing_file() {
        let t = a_then_b();
        let (_, start) = rebuild(&t.path).unwrap();
        std::fs::remove_file(&t.path).unwrap();

        assert_eq!(read_since(&t.path, &start), ReadOutcome::Missing);
    }

    #[test]
    fn end_cursor_points_after_the_last_complete_line() {
        let t = a_then_b();
        t.append(&format!("{}\n", record("last-prompt")));
        let complete = t.len();
        let c = line("C", Some("B"), "user", "being written");
        t.append(&c[..c.len() / 2]);

        assert_eq!(end_cursor(&t.path), Some(cursor(complete, "B")));
    }

    #[test]
    fn end_cursor_of_a_long_file_is_where_rebuild_ends() {
        // Longer than the tail `end_cursor` scans first, with chain entries
        // inside that tail.
        let padding = "x".repeat(16 * 1024);
        let mut lines = vec![line("0", None, "user", &padding)];
        for i in 1..40 {
            lines.push(line(
                &i.to_string(),
                Some(&(i - 1).to_string()),
                "assistant",
                &padding,
            ));
        }
        let t = Transcript::new(&lines);
        assert!(t.len() > 2 * TAIL_BYTES);

        let (_, end) = rebuild(&t.path).unwrap();
        assert_eq!(end, cursor(t.len(), "39"));
        assert_eq!(end_cursor(&t.path), Some(end));
    }

    #[test]
    fn end_cursor_reads_the_whole_file_when_its_tail_has_no_chain_entry() {
        let t = a_then_b();
        let mut big = json!({"type": "file-history-snapshot", "messageId": "B"});
        big["snapshot"] = json!("x".repeat(TAIL_BYTES as usize + 1024));
        t.append(&format!("{big}\n"));

        assert_eq!(end_cursor(&t.path), Some(cursor(t.len(), "B")));
    }

    #[test]
    fn end_cursor_takes_no_entry_out_of_a_line_its_tail_cuts() {
        // A damaged line: a record and an entry run together, so the line as
        // a whole is no JSON. The tail `end_cursor` scans first starts right
        // at the entry, which read alone would pass for a line.
        let z = line("Z", Some("B"), "user", "run together with a record");
        let t = a_then_b();
        t.append(&format!("{}{z}\n", record("mode")));
        let mut filler = json!({"type": "file-history-snapshot", "snapshot": ""});
        let room = TAIL_BYTES as usize - (z.len() + 1);
        let unpadded = filler.to_string().len() + 1;
        filler["snapshot"] = json!("x".repeat(room - unpadded));
        t.append(&format!("{filler}\n"));
        let bytes = std::fs::read(&t.path).unwrap();
        let tail = &bytes[bytes.len() - TAIL_BYTES as usize..];
        assert!(tail.starts_with(z.as_bytes()));

        let (_, end) = rebuild(&t.path).unwrap();
        assert_eq!(end, cursor(t.len(), "B"));
        assert_eq!(end_cursor(&t.path), Some(end));
    }

    #[test]
    fn end_cursor_has_no_leaf_before_the_first_chain_entry() {
        // A session that has just started: records only, no message yet.
        let t = Transcript::new(&[record("mode"), record("permission-mode")]);

        assert_eq!(
            end_cursor(&t.path),
            Some(Cursor {
                offset: t.len(),
                leaf: None
            })
        );
    }

    #[test]
    fn end_cursor_reports_missing_file() {
        let t = a_then_b();
        std::fs::remove_file(&t.path).unwrap();

        assert_eq!(end_cursor(&t.path), None);
    }

    /// `line` as the CLI started this way stamps it.
    fn stamped(line: &str, entrypoint: &str) -> String {
        with(line, "entrypoint", json!(entrypoint))
    }

    #[test]
    fn the_newest_entrypoint_is_that_of_the_newest_entry_that_carries_one() {
        // Started with `claude -p`, then continued in a terminal.
        let t = Transcript::new(&[
            stamped(&line("A", None, "user", "from a script"), "sdk-cli"),
            stamped(&line("B", Some("A"), "assistant", "done"), "sdk-cli"),
            stamped(&line("C", Some("B"), "user", "and now by hand"), "cli"),
        ]);
        assert_eq!(newest_entrypoint(&t.path).as_deref(), Some("cli"));

        // And the other way round: a script continues what a terminal began.
        t.append(&format!(
            "{}\n",
            stamped(
                &line("D", Some("C"), "user", "from a script again"),
                "sdk-cli"
            )
        ));
        assert_eq!(newest_entrypoint(&t.path).as_deref(), Some("sdk-cli"));
    }

    #[test]
    fn the_newest_entrypoint_skips_what_carries_none_and_what_is_no_entry() {
        let t = Transcript::new(&[
            stamped(&line("A", None, "user", "hello"), "cli"),
            // Chain entries without a stamp, of every kind.
            line("B", Some("A"), "assistant", "hi"),
            attachment("C", Some("B")),
            system("D", Some("C")),
            // A stamp of the wrong type is none.
            with(
                &line("E", Some("D"), "user", "more"),
                "entrypoint",
                json!(7),
            ),
            // A record the CLI keeps for itself is no entry, stamp or not.
            stamped(&record("last-prompt"), "sdk-cli"),
            // Nor is a subagent's line.
            with(
                &stamped(&line("F", Some("E"), "assistant", "aside"), "sdk-cli"),
                "isSidechain",
                json!(true),
            ),
            // A reply that only mentions the word.
            line(
                "G",
                Some("E"),
                "assistant",
                r#"it sets "entrypoint":"sdk-cli""#,
            ),
        ]);
        // A line the CLI is still writing is not read.
        let h = stamped(&line("H", Some("G"), "user", "being written"), "sdk-cli");
        t.append(&h[..h.len() - 1]);

        assert_eq!(newest_entrypoint(&t.path).as_deref(), Some("cli"));
    }

    #[test]
    fn a_transcript_without_a_stamped_entry_has_no_entrypoint() {
        let unstamped = a_then_b();
        assert_eq!(newest_entrypoint(&unstamped.path), None);

        // A session that has just started: records only.
        let records = Transcript::new(&[record("mode"), record("permission-mode")]);
        assert_eq!(newest_entrypoint(&records.path), None);

        let empty = Transcript::new(&[]);
        assert_eq!(newest_entrypoint(&empty.path), None);

        std::fs::remove_file(&empty.path).unwrap();
        assert_eq!(newest_entrypoint(&empty.path), None);
    }

    #[test]
    fn the_newest_entrypoint_is_found_however_far_from_the_end_it_is() {
        // Within the tail that is read first, behind entries without a
        // stamp.
        let padding = "x".repeat(16 * 1024);
        let mut lines = vec![stamped(&line("0", None, "user", &padding), "sdk-cli")];
        for i in 1..40 {
            let entry = line(
                &i.to_string(),
                Some(&(i - 1).to_string()),
                "assistant",
                &padding,
            );
            lines.push(if i == 35 {
                stamped(&entry, "cli")
            } else {
                entry
            });
        }
        let t = Transcript::new(&lines);
        assert!(t.len() > 2 * TAIL_BYTES);
        assert_eq!(newest_entrypoint(&t.path).as_deref(), Some("cli"));

        // Before that tail: the whole file is read when the tail has none.
        let t = Transcript::new(&[stamped(&line("A", None, "user", "hello"), "cli")]);
        let mut big = json!({"type": "file-history-snapshot", "messageId": "A"});
        big["snapshot"] = json!("x".repeat(TAIL_BYTES as usize + 1024));
        t.append(&format!("{big}\n"));
        assert_eq!(newest_entrypoint(&t.path).as_deref(), Some("cli"));
    }
}
