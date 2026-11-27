//! Reading a Claude Code transcript (`<id>.jsonl`): the messages of its main
//! chain, and the lines added since a cursor.
//!
//! A transcript is append-only JSON lines. The lines that carry a `uuid` form
//! a tree through `parentUuid`: mostly one straight chain, which branches
//! where the user rewound the conversation and where tools ran in parallel.
//! The main chain runs from the newest such line back to the root, and an
//! entry on any other branch is left out. Every line without a `uuid` is a
//! record the CLI keeps for itself.
//!
//! Everything here reads the file synchronously: call it from a blocking
//! task.

use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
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
    /// The new lines continue the chain. `messages` are the ones they add,
    /// oldest first, and `cursor` is where to read from next time.
    Appended {
        messages: Vec<HistoryMessage>,
        cursor: Cursor,
    },
    /// The file no longer continues from the cursor: the conversation was
    /// rewound, or the file was replaced or cut short. Call [`rebuild`].
    Rebuild,
    /// The file is missing or can't be read.
    Missing,
}

/// A chain entry's place in the conversation tree.
struct Link {
    uuid: String,
    parent: Option<String>,
}

/// The place of a parsed line in the tree. `None` when the line is no chain
/// entry: it has no `uuid`, or it belongs to a subagent's sidechain.
fn link(d: &Value) -> Option<Link> {
    let uuid = d.get("uuid")?.as_str()?;
    if d.get("isSidechain").and_then(Value::as_bool) == Some(true) {
        return None;
    }
    let text = |key: &str| d.get(key).and_then(Value::as_str);
    // A compaction boundary has no `parentUuid`. It names the entry it
    // continues from in `logicalParentUuid`.
    let parent = text("parentUuid").or_else(|| text("logicalParentUuid"));
    Some(Link {
        uuid: uuid.to_string(),
        parent: parent.map(str::to_string),
    })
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

/// The file's bytes from `offset` to its end.
fn read_from(file: &mut File, offset: u64) -> Option<Vec<u8>> {
    file.seek(SeekFrom::Start(offset)).ok()?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).ok()?;
    Some(bytes)
}

/// `uuid` of the last chain entry among complete lines.
fn last_leaf(bytes: &[u8]) -> Option<String> {
    lines(bytes)
        .rev()
        .find_map(|line| link(&parse(line)?))
        .map(|link| link.uuid)
}

/// Read the whole transcript: the messages of its main chain, oldest first,
/// and the cursor at its end. `None` means the file is missing or unreadable.
pub fn rebuild(path: &Path) -> Option<(Vec<HistoryMessage>, Cursor)> {
    let bytes = std::fs::read(path).ok()?;
    let bytes = complete_lines(&bytes);

    // Chain entries in file order. Each one keeps its line, not its parsed
    // value: a transcript runs to tens of megabytes, and holding every line
    // parsed would take several times that.
    let entries: Vec<(Link, &[u8])> = lines(bytes)
        .filter_map(|line| Some((link(&parse(line)?)?, line)))
        .collect();
    let by_uuid: HashMap<&str, usize> = entries
        .iter()
        .enumerate()
        .map(|(i, (link, _))| (link.uuid.as_str(), i))
        .collect();

    // Walk from the newest entry to the root. The walk ends at an entry with
    // no parent, at a parent that is not in this file, or at an entry it
    // already passed: a compaction boundary on a transcript's first line can
    // name a later entry as its logical parent.
    let mut chain: Vec<usize> = Vec::new();
    let mut visited = vec![false; entries.len()];
    let mut next = entries.len().checked_sub(1);
    while let Some(i) = next {
        if std::mem::replace(&mut visited[i], true) {
            break;
        }
        chain.push(i);
        let parent = entries[i].0.parent.as_deref();
        next = parent.and_then(|uuid| by_uuid.get(uuid).copied());
    }

    let messages = chain
        .iter()
        .rev()
        .filter_map(|&i| parse_line(&parse(entries[i].1)?))
        .collect();
    let cursor = Cursor {
        offset: bytes.len() as u64,
        leaf: entries.last().map(|(link, _)| link.uuid.clone()),
    };
    Some((messages, cursor))
}

/// Read the complete lines after `cursor`. A line the CLI is still writing
/// stays for the next call.
pub fn read_since(path: &Path, cursor: &Cursor) -> ReadOutcome {
    let Ok(mut file) = File::open(path) else {
        return ReadOutcome::Missing;
    };
    let Ok(len) = file.metadata().map(|meta| meta.len()) else {
        return ReadOutcome::Missing;
    };
    if len < cursor.offset {
        return ReadOutcome::Rebuild;
    }
    let Some(bytes) = read_from(&mut file, cursor.offset) else {
        return ReadOutcome::Missing;
    };
    let bytes = complete_lines(&bytes);

    let mut leaf = cursor.leaf.clone();
    let mut messages = Vec::new();
    for line in lines(bytes) {
        let Some(d) = parse(line) else {
            continue;
        };
        let Some(link) = link(&d) else {
            continue;
        };
        // Every new entry must hang off the one before it. An entry that
        // hangs off anything else, or off nothing, starts another branch.
        if link.parent != leaf {
            return ReadOutcome::Rebuild;
        }
        leaf = Some(link.uuid);
        messages.extend(parse_line(&d));
    }
    ReadOutcome::Appended {
        messages,
        cursor: Cursor {
            offset: cursor.offset + bytes.len() as u64,
            leaf,
        },
    }
}

/// The cursor at the transcript's end, without its messages: the cursor
/// [`rebuild`] would return. `None` means the file is missing or unreadable.
pub fn end_cursor(path: &Path) -> Option<Cursor> {
    let mut file = File::open(path).ok()?;
    let len = file.metadata().ok()?.len();

    // The newest chain entry is almost always near the end.
    let start = len.saturating_sub(TAIL_BYTES);
    if start > 0 {
        let tail = read_from(&mut file, start)?;
        // The tail starts inside a line. Skip to the first whole one.
        if let Some(first) = tail.iter().position(|&b| b == b'\n') {
            let skipped = first + 1;
            let bytes = complete_lines(&tail[skipped..]);
            if let Some(leaf) = last_leaf(bytes) {
                return Some(Cursor {
                    offset: start + (skipped + bytes.len()) as u64,
                    leaf: Some(leaf),
                });
            }
        }
    }

    let bytes = read_from(&mut file, 0)?;
    let bytes = complete_lines(&bytes);
    Some(Cursor {
        offset: bytes.len() as u64,
        leaf: last_leaf(bytes),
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

    /// A chain entry that is no message, like the `attachment` and `system`
    /// lines between the turns of a real transcript.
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

    /// A→B, the transcript most tests start from.
    fn a_then_b() -> Transcript {
        Transcript::new(&[
            line("A", None, "user", "first prompt"),
            line("B", Some("A"), "assistant", "first answer"),
        ])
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
    fn rebuild_walks_through_entries_that_are_not_messages() {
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
    fn rebuild_stops_at_a_parent_outside_the_file() {
        // A resumed conversation: its first entry continues another file.
        let t = Transcript::new(&[
            line("B", Some("in-another-file"), "assistant", "answer"),
            line("C", Some("B"), "user", "prompt"),
        ]);

        let (messages, end) = rebuild(&t.path).unwrap();

        assert_eq!(ids(&messages), ["B", "C"]);
        assert_eq!(end.leaf.as_deref(), Some("C"));
    }

    #[test]
    fn rebuild_ends_at_an_entry_it_already_visited() {
        // Seen in real transcripts: the first line is a compaction boundary
        // whose logical parent comes later in the same file.
        let t = Transcript::new(&[
            with(
                &line("A", None, "user", "summary of the conversation so far"),
                "logicalParentUuid",
                json!("C"),
            ),
            line("B", Some("A"), "assistant", "answer"),
            line("C", Some("B"), "user", "prompt"),
        ]);

        let (messages, end) = rebuild(&t.path).unwrap();

        assert_eq!(ids(&messages), ["A", "B", "C"]);
        assert_eq!(end.leaf.as_deref(), Some("C"));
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
            line("D", Some("A"), "assistant", "another answer")
        ));

        assert_eq!(read_since(&t.path, &start), ReadOutcome::Rebuild);
    }

    #[test]
    fn read_since_rebuilds_on_a_new_root_after_the_leaf() {
        // No parent and no logical parent: the entry starts a chain of its own.
        let t = a_then_b();
        let (_, start) = rebuild(&t.path).unwrap();
        t.append(&format!("{}\n", line("C", None, "user", "a new start")));

        assert_eq!(read_since(&t.path, &start), ReadOutcome::Rebuild);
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
}
