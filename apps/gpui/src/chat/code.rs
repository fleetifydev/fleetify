//! Code, in the colours of its language.

use std::rc::Rc;

use fleetify_content::code::{colors, Stretch};
use gpui::{App, FontWeight, SharedString, Window};

pub use fleetify_content::code::language_of;

use crate::chat::ink::Ink;
use crate::ui::rich::Look;

type Parts = Vec<(SharedString, Look)>;

/// The colours of a text, which are found beside the window's thread.
#[derive(Default)]
pub struct Colored {
    /// What they are of. It may have become longer since.
    text: SharedString,
    lines: Rc<Vec<Vec<Stretch>>>,
    /// What was asked for last: the text, its language and whether the theme is
    /// dark.
    asked: Option<(SharedString, String, bool)>,
    is_under_way: bool,
}

/// `text` as code in `language`.
pub fn coloured(
    text: &SharedString,
    language: &str,
    ink: &Ink,
    window: &Window,
    cx: &mut App,
) -> Parts {
    let mut all = Parts::new();
    for (nth, line) in lines_of(text, language, ink, window, cx)
        .into_iter()
        .enumerate()
    {
        if nth > 0 {
            all.push(("\n".into(), plain(ink)));
        }
        all.extend(line);
    }
    all
}

/// The lines of `text`, each as code in `language`.
pub fn lines_of(
    text: &SharedString,
    language: &str,
    ink: &Ink,
    window: &Window,
    cx: &mut App,
) -> Vec<Parts> {
    let (before, stretches) = ask(text, language, ink, window, cx);
    // A text that is being written keeps the colours that it has.
    let mut before = before.split('\n').zip(stretches.iter());
    let mut goes_on = true;
    let lines = text.split('\n').map(|line| {
        let before = before.next().filter(|_| goes_on);
        goes_on = before.is_some_and(|(before, _)| before == line);
        let stretches = before.filter(|(before, _)| line.starts_with(*before));
        parts(line, stretches.map_or(&[], |(_, stretches)| stretches), ink)
    });
    lines.collect()
}

/// What is known of the colours of the next text, and of what text that is.
/// Those that aren't known yet are found, and the view is drawn again then.
fn ask(
    text: &SharedString,
    language: &str,
    ink: &Ink,
    window: &Window,
    cx: &mut App,
) -> (SharedString, Rc<Vec<Vec<Stretch>>>) {
    let is_dark = ink.palette.dark;
    let key = ink.key();
    let mut all = ink.kept.colored.borrow_mut();
    let own = all.entry(key).or_default();
    let known = (own.text.clone(), own.lines.clone());
    let is_asked = own
        .asked
        .as_ref()
        .is_some_and(|(asked, name, dark)| asked == text && name == language && *dark == is_dark);
    if is_asked || own.is_under_way {
        return known;
    }
    own.asked = Some((text.clone(), language.to_owned(), is_dark));
    own.is_under_way = true;
    let (view, kept) = (window.current_view(), ink.kept.clone());
    let (text, language) = (text.clone(), language.to_owned());
    let found = cx.background_executor().spawn({
        let text = text.clone();
        async move { colors(&text, &language, is_dark) }
    });
    cx.spawn(async move |cx| {
        let lines = found.await.unwrap_or_default();
        if let Some(own) = kept.colored.borrow_mut().get_mut(&key) {
            own.is_under_way = false;
            (own.text, own.lines) = (text, Rc::new(lines));
        }
        cx.update(|cx| cx.notify(view));
    })
    .detach();
    known
}

fn parts(line: &str, stretches: &[Stretch], ink: &Ink) -> Parts {
    let mut parts = Parts::with_capacity(stretches.len() + 1);
    let mut start = 0;
    for stretch in stretches {
        let Some(part) = line.get(start..stretch.end) else {
            break;
        };
        start = stretch.end;
        let look = Look {
            color: Some(gpui::rgb(stretch.color).into()),
            weight: stretch.is_bold.then_some(FontWeight::BOLD),
            italic: stretch.is_italic,
            underlined: stretch.is_underlined,
            struck: stretch.is_struck,
            ..Look::default()
        };
        parts.push((part.to_owned().into(), look));
    }
    if start < line.len() || parts.is_empty() {
        parts.push((line[start..].to_owned().into(), plain(ink)));
    }
    parts
}

fn plain(ink: &Ink) -> Look {
    Look {
        color: Some(ink.palette.high()),
        ..Look::default()
    }
}
