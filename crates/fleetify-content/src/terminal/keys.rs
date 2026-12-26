//! What a program reads when the user presses a key, as xterm has it.

use alacritty_terminal::term::TermMode;

use super::Screen;

/// A key that isn't simply a letter.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum), uniffi(name = "TerminalKey"))]
pub enum Key {
    /// A letter, as it is with Shift but without the other keys.
    Letter {
        letter: String,
    },
    Enter,
    Tab,
    Backspace,
    Escape,
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
    Insert,
    Delete,
    /// F1 to F12.
    F {
        number: u8,
    },
}

/// The keys held along with it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[cfg_attr(
    feature = "uniffi",
    derive(uniffi::Record),
    uniffi(name = "TerminalHeld")
)]
pub struct Held {
    pub shift: bool,
    /// Option on a Mac.
    pub alt: bool,
    pub control: bool,
}

impl Held {
    /// How xterm counts them.
    fn count(self) -> u8 {
        u8::from(self.shift) + 2 * u8::from(self.alt) + 4 * u8::from(self.control)
    }
}

impl Screen {
    /// What the program reads for `key`. Nothing for one that means nothing to
    /// it.
    pub fn key(&self, key: &Key, held: Held) -> Option<Vec<u8>> {
        let with = held.count();
        let plain = |text: &str| {
            let escape = if held.alt { "\x1b" } else { "" };
            Some(format!("{escape}{text}").into_bytes())
        };
        // Arrows, and Home and End.
        let way = |letter: char| {
            let text = match with {
                0 if self.has(TermMode::APP_CURSOR) => format!("\x1bO{letter}"),
                0 => format!("\x1b[{letter}"),
                _ => format!("\x1b[1;{}{letter}", with + 1),
            };
            Some(text.into_bytes())
        };
        let numbered = |number: u8| {
            let text = match with {
                0 => format!("\x1b[{number}~"),
                _ => format!("\x1b[{number};{}~", with + 1),
            };
            Some(text.into_bytes())
        };
        // Alt with an arrow goes by words, as Control does; a Mac's shells know
        // that by other keys.
        let is_alt = with == 2;
        let is_mac = cfg!(target_os = "macos");
        match key {
            Key::Letter { letter } => self.letter(letter, held),
            Key::Enter => plain("\r"),
            Key::Tab if held.shift => Some(b"\x1b[Z".to_vec()),
            Key::Tab => plain("\t"),
            Key::Backspace if held.control => plain("\x08"),
            Key::Backspace => plain("\x7f"),
            Key::Escape => plain("\x1b"),
            Key::Left if is_alt && is_mac => Some(b"\x1bb".to_vec()),
            Key::Right if is_alt && is_mac => Some(b"\x1bf".to_vec()),
            Key::Left if is_alt => Some(b"\x1b[1;5D".to_vec()),
            Key::Right if is_alt => Some(b"\x1b[1;5C".to_vec()),
            Key::Up if is_alt && !is_mac => Some(b"\x1b[1;5A".to_vec()),
            Key::Down if is_alt && !is_mac => Some(b"\x1b[1;5B".to_vec()),
            Key::Up => way('A'),
            Key::Down => way('B'),
            Key::Right => way('C'),
            Key::Left => way('D'),
            Key::Home => way('H'),
            Key::End => way('F'),
            Key::PageUp => numbered(5),
            Key::PageDown => numbered(6),
            Key::Insert => numbered(2),
            Key::Delete => numbered(3),
            Key::F {
                number: number @ 1..=4,
            } => {
                let letter = ['P', 'Q', 'R', 'S'][usize::from(number - 1)];
                let text = match with {
                    0 => format!("\x1bO{letter}"),
                    _ => format!("\x1b[1;{}{letter}", with + 1),
                };
                Some(text.into_bytes())
            }
            Key::F { number } => {
                let known = [15, 17, 18, 19, 20, 21, 23, 24];
                let at = usize::from(number.checked_sub(5)?);
                numbered(*known.get(at)?)
            }
        }
    }

    fn letter(&self, letter: &str, held: Held) -> Option<Vec<u8>> {
        let mut bytes = letter.as_bytes().to_vec();
        if held.control {
            let first = letter.chars().next()?;
            let byte = match first.to_ascii_lowercase() {
                first @ 'a'..='z' => first as u8 - b'a' + 1,
                ' ' | '2' | '@' => 0,
                '3' | '[' => 0x1b,
                '4' | '\\' => 0x1c,
                '5' | ']' => 0x1d,
                '6' | '^' => 0x1e,
                '7' | '/' | '-' | '_' => 0x1f,
                '8' | '?' => 0x7f,
                _ => return None,
            };
            bytes = vec![byte];
        }
        if held.alt {
            bytes.insert(0, 0x1b);
        }
        (!bytes.is_empty()).then_some(bytes)
    }

    /// What the program reads for text that is pasted.
    pub fn paste(&self, text: &str) -> Vec<u8> {
        let text = text.replace("\r\n", "\r").replace('\n', "\r");
        if !self.has(TermMode::BRACKETED_PASTE) {
            return text.into_bytes();
        }
        // It can't end the paste itself.
        let text = text.replace('\x1b', "\u{241b}");
        format!("\x1b[200~{text}\x1b[201~").into_bytes()
    }

    /// What the program reads when the terminal gets the keyboard, or loses it,
    /// if it asked for that.
    pub fn focus(&self, has: bool) -> Option<Vec<u8>> {
        let text: &[u8] = if has { b"\x1b[I" } else { b"\x1b[O" };
        self.has(TermMode::FOCUS_IN_OUT).then(|| text.to_vec())
    }
}
