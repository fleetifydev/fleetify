//! The outline of a transcript (`TranscriptOutline` in `session-details.tsx`):
//! what the user said, to go back to.

use fleetify_content::directives::clean_user_text;

use super::message::{Block, Message, Role};
use super::notes::Input;

/// How many of the user's messages it lists: the last ones.
pub const MOST: usize = 16;
/// One of the user's is passed once it is this far below the page's top.
pub const PASSED: f32 = 80.0;
/// More letters of one than this don't fit in its row.
const LONGEST: usize = 200;

/// The start of what the user said in `message`, on one line. `None` for one
/// that isn't the user's, has no words or is for the app.
pub fn ask(message: &Message) -> Option<String> {
    if message.role != Role::User || Input::of(message).is_some() {
        return None;
    }
    let text = message.content.iter().find_map(Block::text)?;
    if text.trim_start().starts_with("[fleet:") {
        return None;
    }
    let mut ask = String::new();
    for word in clean_user_text(text).split_whitespace() {
        if !ask.is_empty() {
            ask.push(' ');
        }
        ask.extend(word.chars().take(LONGEST));
        if ask.len() >= LONGEST {
            break;
        }
    }
    (!ask.is_empty()).then_some(ask)
}
