//! What is typed into a terminal. Letters come as text, so that an input method
//! can make them; every other key is asked for before the app's own keys are.

use std::ops::Range;

use fleetify_content::terminal::Key;
use gpui::{Bounds, Context, EntityInputHandler, Keystroke, Pixels, Point, UTF16Selection, Window};

use super::{held, TerminalView};

impl TerminalView {
    /// Takes a key. Whether it was the terminal's.
    pub(super) fn press(&mut self, pressed: &Keystroke, cx: &mut Context<Self>) -> bool {
        let with = pressed.modifiers;
        // An input method has its own use for them.
        if with.platform || !self.composed.is_empty() {
            return false;
        }
        match pressed.key.as_str() {
            "c" if with.control && with.shift => {
                self.copy(cx);
                return true;
            }
            "insert" if with.control => {
                self.copy(cx);
                return true;
            }
            "v" if with.control && with.shift => {
                self.paste(cx.read_from_clipboard().and_then(|item| item.text()), cx);
                return true;
            }
            "insert" if with.shift => {
                self.paste(cx.read_from_clipboard().and_then(|item| item.text()), cx);
                return true;
            }
            _ => {}
        }
        let Some(key) = key(pressed) else {
            return false;
        };
        if let Some(terminal) = &self.terminal {
            terminal.type_in(|screen| screen.key(&key, held(with)));
        }
        true
    }
}

/// The terminal's key for one that is pressed. None for what is typed as text,
/// and for what isn't a key of its own.
fn key(pressed: &Keystroke) -> Option<Key> {
    let with = pressed.modifiers;
    Some(match pressed.key.as_str() {
        "enter" => Key::Enter,
        "tab" => Key::Tab,
        "backspace" => Key::Backspace,
        "escape" => Key::Escape,
        "up" => Key::Up,
        "down" => Key::Down,
        "left" => Key::Left,
        "right" => Key::Right,
        "home" => Key::Home,
        "end" => Key::End,
        "pageup" => Key::PageUp,
        "pagedown" => Key::PageDown,
        "insert" => Key::Insert,
        "delete" => Key::Delete,
        name => {
            let nth = name.strip_prefix('f').and_then(|nth| nth.parse().ok());
            if let Some(number) = nth {
                return Some(Key::F { number });
            }
            let letter = if name == "space" { " " } else { name };
            // Control with Alt is how some keyboards reach a letter.
            let is_typed = pressed
                .key_char
                .as_deref()
                .is_some_and(|char| char != letter);
            let is_text = !with.control && !with.alt || with.control && with.alt && is_typed;
            if is_text || letter.chars().count() != 1 {
                return None;
            }
            let letter = if with.shift && with.alt {
                pressed
                    .key_char
                    .clone()
                    .unwrap_or_else(|| letter.to_uppercase())
            } else {
                letter.to_owned()
            };
            Key::Letter { letter }
        }
    })
}

/// It has no text of its own but what is composed.
impl EntityInputHandler for TerminalView {
    fn text_for_range(
        &mut self,
        _: Range<usize>,
        _: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        None
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let at = self.composed.encode_utf16().count();
        Some(UTF16Selection {
            range: at..at,
            reversed: false,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        let is_composing = !self.composed.is_empty();
        is_composing.then(|| 0..self.composed.encode_utf16().count())
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.composed.clear();
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.composed.clear();
        if let Some(terminal) = self.terminal.as_ref().filter(|_| !text.is_empty()) {
            let text = text.replace('\n', "\r");
            terminal.type_in(|_| Some(text.into_bytes()));
        }
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        _: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        text.clone_into(&mut self.composed);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        _: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let frame = self.frame()?;
        let cursor = frame.cursor.as_ref()?;
        Some(self.bounds(cursor.row, cursor.column, 1))
    }

    fn character_index_for_point(
        &mut self,
        _: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}
