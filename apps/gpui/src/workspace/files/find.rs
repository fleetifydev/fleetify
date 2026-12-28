//! Finding and replacing in the file that shows.

use gpui::{
    div, prelude::*, px, AnyElement, Context, Div, Entity, Focusable as _, MouseButton, Window,
};
use gpui_base::input::{Escape, InputEvent, InputState};

use super::FilesView;
use crate::assets::Icon;
use crate::theme::{hsla, Palette};
use crate::ui::button::pressable;
use crate::ui::field::{field, hinted};
use crate::ui::icon::icon;
use crate::ui::text::label;
use crate::ui::tooltip::titled;

pub struct Find {
    query: Entity<InputState>,
    other: Entity<InputState>,
    pub is_open: bool,
    /// Upper and lower letters are others.
    is_exact: bool,
}

impl Find {
    pub fn new(window: &mut Window, cx: &mut Context<FilesView>) -> Self {
        let query = field("Find", window, cx);
        let other = field("Replace", window, cx);
        cx.subscribe(&query, |this: &mut FilesView, _, event, cx| match event {
            InputEvent::Change => this.look_again(cx),
            InputEvent::PressEnter { shift, .. } => this.go_on(!shift, cx),
            InputEvent::Focus | InputEvent::Blur => {}
        })
        .detach();
        cx.subscribe(&other, |this: &mut FilesView, _, event, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.replace(false, cx);
            }
        })
        .detach();
        Self {
            query,
            other,
            is_open: false,
            is_exact: false,
        }
    }
}

impl FilesView {
    /// Opens the row, with what is selected in its field.
    pub(super) fn find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self
            .now
            .file
            .as_ref()
            .is_none_or(|file| file.text.is_none())
            || self.shows_page()
        {
            return;
        }
        self.find.is_open = true;
        let selected = self.written.editor().read(cx).selected_value();
        let query = self.find.query.clone();
        query.update(cx, |query, cx| {
            if !selected.is_empty() && !selected.contains('\n') {
                query.set_value(selected, window, cx);
            }
            query.select_all(window, cx);
        });
        self.look_again(cx);
        window.on_next_frame(move |window, cx| {
            query.read(cx).focus_handle(cx).focus(window, cx);
        });
        cx.notify();
    }

    pub(super) fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.find.is_open = false;
        self.written.editor().update(cx, |editor, cx| {
            editor.close_search(cx);
            editor.focus_handle(cx).focus(window, cx);
        });
        cx.notify();
    }

    /// Looks for it in the text as it is now.
    pub(super) fn look_again(&mut self, cx: &mut Context<Self>) {
        if !self.find.is_open {
            return;
        }
        let query = self.find.query.read(cx).value();
        let is_exact = self.find.is_exact;
        self.written.editor().update(cx, |editor, cx| {
            editor.set_search_query(query.to_string(), !is_exact, cx);
        });
        cx.notify();
    }

    fn go_on(&mut self, is_forward: bool, cx: &mut Context<Self>) {
        self.written.editor().update(cx, |editor, cx| {
            if is_forward {
                editor.next_search_match(cx);
            } else {
                editor.previous_search_match(cx);
            }
        });
        cx.notify();
    }

    fn replace(&mut self, all: bool, cx: &mut Context<Self>) {
        let other = self.find.other.read(cx).value();
        let window = cx.active_window();
        let editor = self.written.editor().clone();
        if let Some(window) = window {
            // Once this is done: the editor tells this view what changed.
            cx.defer(move |cx| {
                let _ = window.update(cx, |_, window, cx| {
                    editor.update(cx, |editor, cx| {
                        if all {
                            editor.replace_all_search_matches(&other, window, cx);
                        } else {
                            editor.replace_current_search_match(&other, window, cx);
                        }
                    });
                });
            });
        }
    }

    pub(super) fn find_rows(
        &self,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        if !self.find.is_open || self.shows_page() {
            return None;
        }
        let editor = self.written.editor().read(cx);
        let session = editor.search_session();
        let (count, at) = (session.matcher.len(), session.matcher.current_match_index());
        let is_searched = !self.find.query.read(cx).value().is_empty();
        let says = match (is_searched, count) {
            (false, _) => None,
            (true, 0) => Some("No match".to_owned()),
            (true, count) => Some(format!("{} of {count}", at + 1)),
        };
        let says = says.map(|says| {
            div()
                .flex_none()
                .text_size(px(12.0))
                .text_color(palette.dim())
                .child(label(says).tabular())
        });
        let up = square("Previous match", Icon::ChevronUp, palette)
            .on_click(cx.listener(|this, _, _, cx| this.go_on(false, cx)));
        let down = square("Next match", Icon::ChevronDown, palette)
            .on_click(cx.listener(|this, _, _, cx| this.go_on(true, cx)));
        let close = square("Close", Icon::X, palette)
            .on_click(cx.listener(|this, _, window, cx| this.close_find(window, cx)));
        let is_exact = self.find.is_exact;
        let exact =
            words("Match case", "Aa", is_exact, palette).on_click(cx.listener(|this, _, _, cx| {
                this.find.is_exact = !this.find.is_exact;
                this.look_again(cx);
            }));
        let one = words("Replace this match", "Replace", false, palette)
            .on_click(cx.listener(|this, _, _, cx| this.replace(false, cx)));
        let all = words("Replace every match", "All", false, palette)
            .on_click(cx.listener(|this, _, _, cx| this.replace(true, cx)));
        let query = self.typed_in(&self.find.query, says, palette, window, cx);
        let other = self.typed_in(&self.find.other, None, palette, window, cx);
        let row = || div().flex().items_center().gap(px(4.0));
        Some(
            div()
                .flex()
                .flex_none()
                .flex_col()
                .gap(px(6.0))
                .px(px(10.0))
                .py(px(8.0))
                .border_b_1()
                .border_color(hsla(palette.theme.color.border.subtle))
                .capture_action(cx.listener(|this, _: &Escape, window, cx| {
                    cx.stop_propagation();
                    this.close_find(window, cx);
                }))
                .child(
                    row()
                        .child(query)
                        .child(titled(exact, "Match case"))
                        .child(titled(up, "Previous match"))
                        .child(titled(down, "Next match"))
                        .child(titled(close, "Close")),
                )
                .child(
                    row()
                        .child(other)
                        .child(titled(one, "Replace this match"))
                        .child(titled(all, "Replace every match")),
                ),
        )
    }

    fn typed_in(
        &self,
        of: &Entity<InputState>,
        says: Option<Div>,
        palette: Palette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let focus = of.read(cx).focus_handle(cx);
        let edge = if focus.is_focused(window) { 0.16 } else { 0.0 };
        div()
            .id(("find", of.entity_id()))
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap(px(8.0))
            .h(px(28.0))
            .px(px(9.0))
            .rounded(px(7.0))
            .border_1()
            .border_color(palette.fg(edge))
            .bg(palette.fg(0.06))
            .cursor_text()
            .text_size(px(13.0))
            .text_color(palette.high())
            .on_click(move |_, window, cx| focus.focus(window, cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(hinted(of, palette.dim(), palette, cx)),
            )
            .children(says)
            .into_any_element()
    }
}

fn square(name: &'static str, which: Icon, palette: Palette) -> gpui::Stateful<Div> {
    pressable(name, name)
        .flex_none()
        .justify_center()
        .size(px(26.0))
        .rounded(px(7.0))
        .text_color(palette.dim())
        .hover(|button| button.bg(palette.fg(0.08)).text_color(palette.high()))
        .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
        .child(icon(which, 14.0))
}

fn words(
    name: &'static str,
    says: &'static str,
    is_on: bool,
    palette: Palette,
) -> gpui::Stateful<Div> {
    pressable(name, name)
        .flex_none()
        .justify_center()
        .h(px(26.0))
        .px(px(8.0))
        .rounded(px(7.0))
        .text_size(px(12.0))
        .text_color(if is_on { palette.high() } else { palette.dim() })
        .when(is_on, |button| button.bg(palette.fg(0.08)))
        .hover(|button| button.bg(palette.fg(0.08)).text_color(palette.high()))
        .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
        .child(label(says))
}
