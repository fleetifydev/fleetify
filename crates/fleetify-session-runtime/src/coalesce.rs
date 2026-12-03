//! Merges consecutive stream chunks, so the log stores fewer, larger records.
//!
//! An agent streams its reply and its thinking as many small frames a second:
//! `{"type":"message_delta","delta":{"type":"text","text":…}}` and
//! `{"type":"thinking","text":…}`. A [`Coalescer`] holds one such chunk and
//! appends to it the text of each following chunk that matches it, so a run of
//! them becomes one frame.

use serde_json::Value;

/// Whether `frame` is a stream chunk: a `message_delta` or a `thinking` frame.
pub fn is_chunk(frame: &Value) -> bool {
    text_path(frame).is_some()
}

/// Merges consecutive stream chunks into one frame.
///
/// Every frame goes through [`push`](Self::push), in order, and the frames it
/// returns are published, in order. It holds at most one chunk, until a frame
/// that doesn't merge into it arrives, its text reaches the size limit, or
/// [`take`](Self::take) releases it on a tick.
#[derive(Debug)]
pub struct Coalescer {
    /// A held chunk whose text reaches this many bytes is released at once.
    max_bytes: usize,
    /// The chunk that following chunks merge into.
    held: Option<Value>,
}

impl Coalescer {
    /// A coalescer that releases a held chunk as soon as its text reaches
    /// `max_bytes` bytes of UTF-8.
    pub fn new(max_bytes: usize) -> Self {
        Self {
            max_bytes,
            held: None,
        }
    }

    /// Takes the next frame and returns the frames to publish now, in order.
    ///
    /// A chunk merges into the held one when both have the same `type` and
    /// every other field is equal: its text (`delta.text` in a
    /// `message_delta`, `text` in a `thinking` frame) is appended to the held
    /// one's. A chunk that can't merge releases the held one and is held
    /// instead; a chunk with no text never merges. Any other frame releases
    /// the held chunk, then passes through. A held chunk whose text reaches the
    /// size limit is released at once.
    pub fn push(&mut self, frame: Value) -> Vec<Value> {
        let mut out = Vec::new();
        if !is_chunk(&frame) {
            out.extend(self.held.take());
            out.push(frame);
            return out;
        }
        match &mut self.held {
            Some(held) if mergeable(held, &frame) => append_text(held, &frame),
            slot => out.extend(slot.replace(frame)),
        }
        if self
            .held
            .as_ref()
            .is_some_and(|held| text_len(held) >= self.max_bytes)
        {
            out.extend(self.held.take());
        }
        out
    }

    /// Releases the held chunk, if there is one.
    pub fn take(&mut self) -> Option<Value> {
        self.held.take()
    }

    /// Whether no chunk is held.
    pub fn is_empty(&self) -> bool {
        self.held.is_none()
    }
}

/// Where a chunk keeps its text: `delta.text` in a `message_delta`, `text` in a
/// `thinking` frame. `None` for a frame that isn't a chunk.
fn text_path(frame: &Value) -> Option<&'static [&'static str]> {
    match frame.get("type")?.as_str()? {
        "message_delta" => Some(&["delta", "text"]),
        "thinking" => Some(&["text"]),
        _ => None,
    }
}

/// A chunk's text, if it has one.
fn text(chunk: &Value) -> Option<&str> {
    let path = text_path(chunk)?;
    path.iter().try_fold(chunk, |v, key| v.get(*key))?.as_str()
}

/// A chunk's text, if it has one, to append to.
fn text_mut(chunk: &mut Value) -> Option<&mut String> {
    let path = text_path(chunk)?;
    match path.iter().try_fold(chunk, |v, key| v.get_mut(*key))? {
        Value::String(text) => Some(text),
        _ => None,
    }
}

/// The length of a chunk's text in bytes of UTF-8: 0 when it has none.
fn text_len(chunk: &Value) -> usize {
    text(chunk).map_or(0, str::len)
}

/// Whether `next` can merge into `held`: both have their text, and they are
/// equal in every other field, `type` included.
fn mergeable(held: &Value, next: &Value) -> bool {
    text_path(held).is_some_and(|path| same_but_text(held, next, path))
}

/// Appends `next`'s text to `held`'s.
fn append_text(held: &mut Value, next: &Value) {
    if let (Some(text), Some(more)) = (text_mut(held), text(next)) {
        text.push_str(more);
    }
}

/// Whether `a` and `b` are equal everywhere but at `path`, where both hold a
/// string.
fn same_but_text(a: &Value, b: &Value, path: &[&str]) -> bool {
    match (path.split_first(), a, b) {
        (None, Value::String(_), Value::String(_)) => true,
        (Some((key, rest)), Value::Object(a), Value::Object(b)) => {
            a.len() == b.len()
                && a.contains_key(*key)
                && a.iter().all(|(k, v)| match b.get(k) {
                    Some(w) if k == key => same_but_text(v, w, rest),
                    Some(w) => v == w,
                    None => false,
                })
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn delta(text: &str) -> Value {
        json!({"type":"message_delta","delta":{"type":"text","text":text}})
    }
    fn thinking(text: &str) -> Value {
        json!({"type":"thinking","text":text})
    }

    #[test]
    fn consecutive_deltas_become_one_frame() {
        let mut c = Coalescer::new(16 * 1024);
        assert!(c.push(delta("Hel")).is_empty());
        assert!(c.push(delta("lo")).is_empty());
        assert_eq!(c.take(), Some(delta("Hello")));
        assert!(c.is_empty());
    }

    #[test]
    fn another_frame_releases_the_held_chunk_first() {
        let mut c = Coalescer::new(16 * 1024);
        c.push(delta("a"));
        let tool = json!({"type":"tool_start","tool_id":"t1","name":"Bash","input":{}});
        assert_eq!(c.push(tool.clone()), [delta("a"), tool]);
    }

    #[test]
    fn text_and_thinking_do_not_merge_into_each_other() {
        let mut c = Coalescer::new(16 * 1024);
        c.push(thinking("hm"));
        assert_eq!(c.push(delta("a")), [thinking("hm")]);
        assert_eq!(c.take(), Some(delta("a")));
    }

    #[test]
    fn a_delta_of_a_sub_agent_does_not_merge_into_the_parents() {
        let mut c = Coalescer::new(16 * 1024);
        c.push(delta("a"));
        let sub = json!({"type":"message_delta","delta":{"type":"text","text":"b"},"parent_task_id":"p1"});
        assert_eq!(c.push(sub), [delta("a")]);
    }

    #[test]
    fn a_held_chunk_is_released_at_the_size_limit() {
        let mut c = Coalescer::new(8);
        assert!(c.push(delta("1234")).is_empty());
        assert_eq!(c.push(delta("5678")), [delta("12345678")]);
        assert!(c.is_empty());
    }

    #[test]
    fn only_deltas_and_thinking_are_chunks() {
        assert!(is_chunk(&delta("a")) && is_chunk(&thinking("a")));
        assert!(!is_chunk(&json!({"type":"dispatch_stream"})));
    }

    #[test]
    fn thinking_merges_on_its_own_text_field() {
        let mut c = Coalescer::new(16 * 1024);
        assert!(c.push(thinking("hm")).is_empty());
        assert!(c.push(thinking("m")).is_empty());
        assert_eq!(c.take(), Some(thinking("hmm")));
    }

    #[test]
    fn chunks_merge_only_when_every_other_field_is_equal() {
        fn sub(task: &str, kind: &str, text: &str) -> Value {
            json!({"type":"message_delta","delta":{"type":kind,"text":text},"parent_task_id":task})
        }
        let mut c = Coalescer::new(16 * 1024);
        c.push(sub("p1", "text", "a"));
        assert!(c.push(sub("p1", "text", "b")).is_empty());
        assert_eq!(c.push(sub("p2", "text", "c")), [sub("p1", "text", "ab")]);
        assert_eq!(c.push(sub("p2", "code", "d")), [sub("p2", "text", "c")]);
        assert_eq!(c.take(), Some(sub("p2", "code", "d")));
    }

    #[test]
    fn the_size_limit_counts_utf8_bytes_and_applies_to_a_chunk_on_its_own() {
        let mut c = Coalescer::new(4);
        c.push(thinking("hm"));
        // Two characters but four bytes: the chunk reaches the limit by itself.
        assert_eq!(c.push(delta("éé")), [thinking("hm"), delta("éé")]);
        assert!(c.is_empty());
    }

    #[test]
    fn a_chunk_without_text_is_held_but_never_merged() {
        let mut c = Coalescer::new(16 * 1024);
        let bare = || json!({"type":"thinking"});
        assert!(c.push(bare()).is_empty());
        assert_eq!(c.push(bare()), [bare()]);
        assert_eq!(c.take(), Some(bare()));
    }
}
