//! Server-sent events, as they come in.

/// One event of a stream.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Event {
    pub name: String,
    pub data: String,
}

/// Reads a stream's events: blocks of `name: value` lines, each block ended by
/// an empty line.
#[derive(Default)]
pub(crate) struct Lines {
    rest: Vec<u8>,
    /// Up to here there is no end of a line in it.
    searched: usize,
    event: Event,
    has_data: bool,
}

impl Lines {
    /// The events that `bytes` end. One without data says nothing.
    pub fn read(&mut self, bytes: &[u8]) -> Vec<Event> {
        self.rest.extend_from_slice(bytes);
        let mut events = Vec::new();
        let mut start = 0;
        while let Some(end) = self.rest[self.searched..].iter().position(|b| *b == b'\n') {
            let end = self.searched + end;
            let line = String::from_utf8_lossy(&self.rest[start..end]).into_owned();
            start = end + 1;
            self.searched = start;
            let line = line.trim_end_matches('\r');
            if line.is_empty() {
                let event = std::mem::take(&mut self.event);
                if std::mem::take(&mut self.has_data) {
                    events.push(event);
                }
            } else if let Some(name) = line.strip_prefix("event:") {
                name.trim().clone_into(&mut self.event.name);
            } else if let Some(data) = line.strip_prefix("data:") {
                if std::mem::replace(&mut self.has_data, true) {
                    self.event.data.push('\n');
                }
                let data = data.strip_prefix(' ').unwrap_or(data);
                self.event.data.push_str(data);
            }
        }
        self.rest.drain(..start);
        self.searched = self.rest.len();
        events
    }
}
