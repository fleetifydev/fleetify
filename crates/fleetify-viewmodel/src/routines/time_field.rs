//! What a field for a time of day makes of the keys, as WebKit's
//! `<input type="time">`: hour, minute and half of the day, each with the
//! keyboard on its own.

use super::schedule::time_of_day;

/// One part of the field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimePart {
    Hour,
    Minute,
    Half,
}

impl TimePart {
    pub const ALL: [Self; 3] = [Self::Hour, Self::Minute, Self::Half];

    pub fn name(self) -> &'static str {
        match self {
            Self::Hour => "Hours",
            Self::Minute => "Minutes",
            Self::Half => "AM or PM",
        }
    }

    fn before(self) -> Option<Self> {
        match self {
            Self::Hour => None,
            Self::Minute => Some(Self::Hour),
            Self::Half => Some(Self::Minute),
        }
    }

    fn after(self) -> Option<Self> {
        match self {
            Self::Hour => Some(Self::Minute),
            Self::Minute => Some(Self::Half),
            Self::Half => None,
        }
    }
}

/// The time in the field. There is always one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TimeTyping {
    hour: u8,
    minute: u8,
    /// The first figure of a number that may get a second one.
    begun: Option<(TimePart, u8)>,
}

/// What came of a key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Typed {
    /// Where the keyboard goes.
    pub go_to: Option<TimePart>,
}

impl TimeTyping {
    /// `time` is as "09:00".
    pub fn new(time: &str) -> Self {
        let time = time_of_day(time);
        Self {
            hour: time.map_or(9, time::Time::hour),
            minute: time.map_or(0, time::Time::minute),
            begun: None,
        }
    }

    /// "09:00".
    pub fn time(&self) -> String {
        format!("{:02}:{:02}", self.hour, self.minute)
    }

    /// What a part shows.
    pub fn says(&self, part: TimePart) -> String {
        match part {
            TimePart::Hour => {
                let hour = match self.hour % 12 {
                    0 => 12,
                    hour => hour,
                };
                format!("{hour:02}")
            }
            TimePart::Minute => format!("{:02}", self.minute),
            TimePart::Half => if self.hour < 12 { "AM" } else { "PM" }.to_owned(),
        }
    }

    /// Hears the key `key` in a part: "up", "down", "left", "right", or what it
    /// writes. `None` for one that means nothing here.
    pub fn press(&mut self, part: TimePart, key: &str) -> Option<Typed> {
        let mut go_to = None;
        match key {
            "up" | "down" => {
                self.begun = None;
                self.step(part, key == "up");
            }
            "left" => go_to = part.before(),
            "right" => go_to = part.after(),
            "a" | "p" if part == TimePart::Half => {
                let half = if key == "p" { 12 } else { 0 };
                self.hour = self.hour % 12 + half;
            }
            key => {
                let figure = key.parse::<u8>().ok().filter(|figure| *figure < 10)?;
                if part != TimePart::Half && self.write(part, figure) {
                    go_to = part.after();
                }
            }
        }
        if go_to.is_some() {
            self.begun = None;
        }
        Some(Typed { go_to })
    }

    /// Takes over the hour as a clock shows it, in the same half of the day.
    fn set_on_clock(&mut self, hour: u8) {
        self.hour = self.hour / 12 * 12 + hour % 12;
    }

    fn step(&mut self, part: TimePart, is_up: bool) {
        let step = |now: u8, count: u8| {
            let by = if is_up { 1 } else { count - 1 };
            (now + by) % count
        };
        match part {
            TimePart::Hour => self.set_on_clock(step(self.hour % 12, 12)),
            TimePart::Minute => self.minute = step(self.minute, 60),
            TimePart::Half => self.hour = (self.hour + 12) % 24,
        }
    }

    /// Writes a figure, and says whether the part is full then.
    fn write(&mut self, part: TimePart, figure: u8) -> bool {
        let first = self.begun.take().filter(|(of, _)| *of == part);
        let first = first.map(|(_, first)| first);
        let number = first.unwrap_or(0) * 10 + figure;
        // From which first figure on no second one fits.
        let (most, last) = match part {
            TimePart::Hour => (12, 2),
            TimePart::Minute => (59, 6),
            TimePart::Half => return false,
        };
        let number = if number > most { figure } else { number };
        match part {
            // Nothing is zero o'clock: it waits for the second figure.
            TimePart::Hour if number == 0 => {}
            TimePart::Hour => self.set_on_clock(number),
            _ => self.minute = number,
        }
        let is_full = first.is_some() || figure >= last;
        if !is_full {
            self.begun = Some((part, figure));
        }
        is_full
    }
}
