//! What a program reads of the mouse, for one that asked for it.

use alacritty_terminal::term::TermMode;

use super::{Held, Key, Place, Screen};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Button {
    Left,
    Middle,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Press {
    Down(Button),
    Up(Button),
    /// The pointer went elsewhere, with a button held or none.
    Move(Option<Button>),
    /// The wheel turned by one step.
    Wheel {
        up: bool,
    },
}

impl Button {
    fn count(self) -> u8 {
        match self {
            Self::Left => 0,
            Self::Middle => 1,
            Self::Right => 2,
        }
    }
}

impl Screen {
    /// Whether the program has the mouse for itself.
    pub fn takes_mouse(&self) -> bool {
        self.has(TermMode::MOUSE_MODE)
    }

    /// What the program reads for something the mouse did at `place`, if it
    /// asked for that.
    pub fn mouse(&self, press: Press, place: Place, held: Held) -> Option<Vec<u8>> {
        let asked = match press {
            Press::Move(Some(_)) => TermMode::MOUSE_DRAG | TermMode::MOUSE_MOTION,
            Press::Move(None) => TermMode::MOUSE_MOTION,
            _ => TermMode::MOUSE_MODE,
        };
        if !self.has(asked) {
            return None;
        }
        let is_exact = self.has(TermMode::SGR_MOUSE);
        let mut count = match press {
            Press::Down(button) => button.count(),
            // The older way doesn't say which button went up.
            Press::Up(button) if is_exact => button.count(),
            Press::Up(_) => 3,
            Press::Move(button) => 32 + button.map_or(3, Button::count),
            Press::Wheel { up } => 64 + u8::from(!up),
        };
        count += 4 * u8::from(held.shift) + 8 * u8::from(held.alt) + 16 * u8::from(held.control);
        let (column, row) = (place.column + 1, place.row + 1);
        if is_exact {
            let end = if matches!(press, Press::Up(_)) {
                'm'
            } else {
                'M'
            };
            return Some(format!("\x1b[<{count};{column};{row}{end}").into_bytes());
        }
        // It has a byte for each, so a place further away can't be said.
        let byte = |of: usize| u8::try_from(of + 32).ok();
        let mut bytes = b"\x1b[M".to_vec();
        bytes.extend([32 + count, byte(column)?, byte(row)?]);
        Some(bytes)
    }

    /// What the wheel means to a program that has the whole screen and doesn't
    /// ask for the mouse: the arrow keys.
    pub fn wheel_keys(&self, lines: i32) -> Option<Vec<u8>> {
        let is_whole = self.has(TermMode::ALT_SCREEN) && self.has(TermMode::ALTERNATE_SCROLL);
        if !is_whole || self.takes_mouse() || lines == 0 {
            return None;
        }
        let key = if lines > 0 { Key::Up } else { Key::Down };
        let once = self.key(&key, Held::default())?;
        Some(once.repeat(lines.unsigned_abs() as usize))
    }
}
