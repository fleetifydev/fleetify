//! Chats side by side (`stores/app-store.ts`, `chat/split-pane-grid.tsx`): a
//! session that is dropped at the edge of a chat goes beside it.

/// How many there are at most.
pub const MOST: usize = 4;
/// How narrow a chat may be where more than two stand in a row.
const NARROWEST: f64 = 360.0;
/// From how wide on that happens.
const WIDE: f64 = 1700.0;
/// How much of two neighbours the one keeps when the other is widened.
const LEAST: f64 = 0.18;

/// Where over a chat a session is that is dragged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum), uniffi(name = "DropZone"))]
pub enum Zone {
    Left,
    Center,
    Right,
}

impl Zone {
    /// What is so far from the left of a chat of this `width`. One among others
    /// has narrower edges.
    pub fn at(from_left: f64, width: f64, is_split: bool) -> Self {
        let edge = width * if is_split { 0.25 } else { 0.3 };
        if from_left < edge {
            Self::Left
        } else if from_left > width - edge {
            Self::Right
        } else {
            Self::Center
        }
    }

    /// What happens to what is dropped there.
    pub fn says(self, is_split: bool) -> &'static str {
        match self {
            Self::Left => "SPLIT LEFT",
            Self::Right => "SPLIT RIGHT",
            Self::Center if is_split => "REPLACE",
            Self::Center => "REPLACE SESSION",
        }
    }
}

/// The sessions whose chats are side by side. None as long as one chat has all
/// of the page.
#[derive(Debug, Clone, Default, PartialEq)]
#[cfg_attr(
    feature = "uniffi",
    derive(uniffi::Record),
    uniffi(name = "SplitPanes")
)]
pub struct Panes {
    pub sessions: Vec<String>,
    /// How much of its row each has, next to the others in it.
    pub shares: Vec<f64>,
    /// The place of the one that the keys and the sidebar are for.
    pub focused: u32,
}

impl Panes {
    pub fn is_split(&self) -> bool {
        self.sessions.len() > 1
    }

    /// The session that the keys and the sidebar are for.
    pub fn focused(&self) -> Option<&str> {
        let at = self.focused as usize;
        self.sessions.get(at).map(|session| &**session)
    }

    fn place(&self, session: &str) -> Option<usize> {
        self.sessions.iter().position(|one| one == session)
    }

    fn focus_at(&mut self, at: usize) {
        self.focused = u32::try_from(at).unwrap_or(0);
    }

    pub fn focus(&mut self, session: &str) {
        if let Some(at) = self.place(session) {
            self.focus_at(at);
        }
    }

    /// The user opens a session. It takes the place of the focused one, unless
    /// it is there already.
    pub fn open(&mut self, session: &str) {
        if self.place(session).is_some() {
            self.focus(session);
        } else if let Some(focused) = self.sessions.get_mut(self.focused as usize) {
            session.clone_into(focused);
        }
    }

    /// The user drops a session onto the chat of the session `over`. The one
    /// that is `focused` then opens.
    pub fn drop_on(&mut self, over: &str, zone: Zone, session: &str) {
        if !self.is_split() {
            if session == over {
                return;
            }
            self.sessions = match zone {
                // It opens by itself.
                Zone::Center => vec![session.to_owned()],
                Zone::Left => vec![session.to_owned(), over.to_owned()],
                Zone::Right => vec![over.to_owned(), session.to_owned()],
            };
            self.shares = vec![1.0; self.sessions.len()];
            self.focus(session);
            return;
        }
        let Some(at) = self.place(over) else {
            return;
        };
        let from = self.place(session);
        if zone == Zone::Center || self.sessions.len() >= MOST && from.is_none() {
            match from {
                Some(from) => self.sessions.swap(from, at),
                None => session.clone_into(&mut self.sessions[at]),
            }
        } else {
            let share = match from {
                Some(from) => {
                    self.sessions.remove(from);
                    self.shares.remove(from)
                }
                None => self.shares.iter().sum::<f64>() / self.shares.len() as f64,
            };
            // Beside itself it stays where it was.
            let at = self.place(over).unwrap_or(at);
            let is_after = zone == Zone::Right && session != over;
            let at = at + usize::from(is_after);
            self.sessions.insert(at, session.to_owned());
            self.shares.insert(at, share);
        }
        self.focus(session);
    }

    /// Closes the chat of a session. The last one has all of the page again:
    /// it is still `focused` then.
    pub fn close(&mut self, session: &str) {
        let Some(at) = self.place(session) else {
            return;
        };
        let focused = self.focused().map(str::to_owned);
        self.sessions.remove(at);
        self.shares.remove(at);
        self.focus_at(at.min(self.sessions.len().saturating_sub(1)));
        if let Some(focused) = focused.filter(|focused| focused != session) {
            self.focus(&focused);
        }
    }

    /// Closes the chats of sessions that are gone. Whether there were any.
    pub fn keep(&mut self, exists: impl Fn(&str) -> bool) -> bool {
        let all = self.sessions.iter().filter(|session| !exists(session));
        let gone: Vec<_> = all.cloned().collect();
        for session in &gone {
            self.close(session);
        }
        !gone.is_empty()
    }

    /// One chat has all of the page again.
    pub fn leave(&mut self) {
        *self = Self::default();
    }

    /// Gives the one at `left` so much, from 0 to 1, of what it and the next one
    /// have.
    pub fn part(&mut self, left: usize, share: f64) {
        let Some([one, other]) = self.shares.get_mut(left..left + 2) else {
            return;
        };
        let both = *one + *other;
        *one = both * share.clamp(LEAST, 1.0 - LEAST);
        *other = both - *one;
    }

    /// How many stand in a row of this `width`. The others go below.
    pub fn columns(&self, width: f64) -> usize {
        let most = if width >= WIDE {
            (width / NARROWEST) as usize
        } else {
            2
        };
        self.sessions.len().min(most.min(MOST)).max(1)
    }
}
