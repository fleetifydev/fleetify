//! Code, in the colours of its language.

use gpui::SharedString;

use crate::chat::ink::Ink;
use crate::ui::rich::Look;

type Parts = Vec<(SharedString, Look)>;

/// `text` as code in `language`.
pub fn coloured(text: &SharedString, _language: &str, ink: &Ink) -> Parts {
    vec![(text.clone(), plain(ink))]
}

/// The lines of `text`, each as code in `language`.
pub fn lines_of(text: &str, _language: &str, ink: &Ink) -> Vec<Parts> {
    let line = |line: &str| vec![(line.to_owned().into(), plain(ink))];
    text.split('\n').map(line).collect()
}

fn plain(ink: &Ink) -> Look {
    Look {
        color: Some(ink.palette.high()),
        ..Look::default()
    }
}

/// The language of the file at `path`, by the ending of its name.
pub fn language_of(path: &str) -> &str {
    path.rsplit_once('.').map_or("text", |(_, ending)| ending)
}
