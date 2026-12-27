//! Where something is written to: the user's home, or a folder of theirs.

use fleetify_client::protocol::LibraryScope;
use gpui::{div, prelude::*, px, Context, Div, Entity, SharedString, Window};

use super::files::{pick, What};
use super::kit::{picker, segment, segments, SCOPES};
use crate::assets::{mono, Icon};
use crate::state::AppState;
use crate::theme::{palette, Palette};
use crate::ui::icon::icon;
use crate::ui::text::label;
use crate::ui::tooltip::titled;

pub struct ScopeBar {
    state: Entity<AppState>,
    pub scope: LibraryScope,
    pub folder: String,
    /// What is said of the home.
    note: Option<&'static str>,
    /// Whether the system's window is open.
    is_picking: bool,
}

impl ScopeBar {
    pub fn new(
        state: Entity<AppState>,
        scope: LibraryScope,
        folder: String,
        note: Option<&'static str>,
    ) -> Self {
        Self {
            state,
            scope,
            folder,
            note,
            is_picking: false,
        }
    }

    fn pick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_picking {
            return;
        }
        self.is_picking = true;
        let picked = pick(What::Folder, cx);
        cx.spawn_in(window, async move |this, cx| {
            let picked = picked.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.is_picking = false;
                match picked {
                    Ok(Some(folder)) => this.folder = folder.display().to_string(),
                    Ok(None) => {}
                    Err(why) => this.state.read(cx).overlays.clone().update(cx, |all, cx| {
                        all.tell("Couldn't pick a folder", why, window, cx);
                    }),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn folder(&self, palette: Palette, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let is_picked = !self.folder.is_empty();
        let title = if is_picked {
            SharedString::from(&self.folder)
        } else {
            "Choose a folder".into()
        };
        let words = if is_picked {
            title.clone()
        } else {
            "Choose folder…".into()
        };
        let mark = div()
            .flex()
            .flex_none()
            .text_color(palette.dim())
            .child(icon(Icon::FolderOpen, 13.0));
        // A path is in the letters of one where it is all that is shown.
        let is_mono = is_picked && self.note.is_some();
        let words = div()
            .flex()
            .min_w_0()
            .when(is_mono, |words| words.font_family(mono(cx)))
            .text_color(if is_picked {
                palette.high()
            } else {
                palette.dim()
            })
            .child(label(words).cut());
        let button = picker("Choose folder", palette, window, cx)
            .max_w(px(320.0))
            .child(mark)
            .child(words)
            .on_click(cx.listener(|this, _, window, cx| this.pick(window, cx)));
        div().flex().min_w_0().child(titled(button, title))
    }
}

impl Render for ScopeBar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let scopes = SCOPES.map(|(scope, name)| {
            segment(name, self.scope == scope, true, palette, window, cx).on_click(cx.listener(
                move |this, _, _, cx| {
                    this.scope = scope;
                    cx.notify();
                },
            ))
        });
        let is_global = self.scope == LibraryScope::Global;
        let note = self.note.filter(|_| is_global);
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(10.0))
            .child(segments(scopes, palette))
            .children(note.map(|note| {
                div()
                    .flex()
                    .text_size(px(11.5))
                    .text_color(palette.dim())
                    .child(label(note))
            }))
            .children((!is_global).then(|| self.folder(palette, window, cx)))
    }
}
