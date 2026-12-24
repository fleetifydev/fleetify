//! The button that keeps a message in the memory of its project.

use std::time::Duration;

use gpui::{div, prelude::*, px, AnyElement, App, Entity, Window};

use crate::assets::Icon;
use crate::chat::ink::{CopyLook, Ink};
use crate::ui::button::{fading, Fades};
use crate::ui::icon::icon;

const STAYS: Duration = Duration::from_millis(2400);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Saving {
    Not,
    Now,
    Done,
}

pub fn save_button(
    look: CopyLook,
    text: String,
    ink: &Ink,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let id = ink.id("save");
    let high = ink.palette.high();
    window.with_id(id.clone(), |window| {
        let saving = window.use_keyed_state("saving", cx, |_, _| Saving::Not);
        let is_saved = *saving.read(cx) == Saving::Done;
        let fades = Fades {
            rest: if is_saved { high } else { look.rest },
            hovered: look.under,
            background: look.hovered,
            duration: Duration::from_millis(120),
        };
        let (title, shown) = if is_saved {
            ("Saved to memory", Icon::BookmarkCheck)
        } else {
            ("Save to memory", Icon::Bookmark)
        };
        let ink = ink.clone();
        let button = Ink::held(fading("button", title, &fades, window, cx))
            .size(px(22.0))
            .rounded(px(look.radius))
            .child(icon(shown, 12.0).stroke(look.stroke))
            .on_click(move |_, _, cx| save(&saving, &ink, &text, cx));
        div().id(id).flex_none().child(button).into_any_element()
    })
}

fn save(saving: &Entity<Saving>, ink: &Ink, text: &str, cx: &mut App) {
    if *saving.read(cx) == Saving::Now {
        return;
    }
    saving.write(cx, Saving::Now);
    let (client, runtime) = {
        let state = ink.state.read(cx);
        (state.client.clone(), state.runtime.clone())
    };
    let (session, title, text) = (ink.session.clone(), title_of(text), text.to_owned());
    let kept = runtime.spawn(async move { client.remember(&session, &title, &text).await });
    let saving = saving.downgrade();
    cx.spawn(async move |cx| {
        let is_kept = match kept.await {
            Ok(Ok(())) => true,
            Ok(Err(error)) => {
                tracing::warn!(%error, "couldn't save a message to memory");
                false
            }
            Err(_) => false,
        };
        let next = if is_kept { Saving::Done } else { Saving::Not };
        let _ = saving.update(cx, |saving, cx| {
            *saving = next;
            cx.notify();
        });
        if is_kept {
            cx.background_executor().timer(STAYS).await;
            let _ = saving.update(cx, |saving, cx| {
                *saving = Saving::Not;
                cx.notify();
            });
        }
    })
    .detach();
}

/// The first line that says something, without its markdown.
fn title_of(text: &str) -> String {
    let line = text.lines().map(str::trim).find(|line| !line.is_empty());
    let line = line.unwrap_or("Saved message");
    let line = line.trim_start_matches('#').trim_start();
    let line = line
        .strip_prefix(['-', '*', '•'])
        .filter(|rest| !rest.starts_with('*'))
        .map_or(line, str::trim_start);
    let bold = line
        .strip_prefix("**")
        .and_then(|line| line.strip_suffix("**"));
    let title: String = bold.unwrap_or(line).chars().take(120).collect();
    if title.is_empty() {
        "Saved message".to_owned()
    } else {
        title
    }
}
