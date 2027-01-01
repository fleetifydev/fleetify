//! The menu on selected text (`ChatContextMenu`).

use fleetify_tokens::typography::size as sizes;
use gpui::{
    div, prelude::*, px, App, ClipboardItem, Context, DismissEvent, Div, Entity, EventEmitter,
    FocusHandle, Focusable, FontWeight, Pixels, Point, SharedString, Stateful, Window,
};

use crate::assets::Icon;
use crate::chat::transcript::{Compose, TranscriptView};
use crate::overlays::Overlays;
use crate::shell::Cancel;
use crate::state::open_page;
use crate::theme::{cast, hsla, palette, Palette};
use crate::ui::button::pressable;
use crate::ui::icon::icon;
use crate::ui::text::label;

const WIDTH: f32 = 200.0;
const HEIGHT: f32 = 206.0;

struct SelectionMenu {
    from: Entity<TranscriptView>,
    text: String,
    at: Point<Pixels>,
    focus: FocusHandle,
}

impl EventEmitter<DismissEvent> for SelectionMenu {}

impl Focusable for SelectionMenu {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// Opens the menu for `text`, which is selected in `from`, over the window.
/// `from` can't be read here: it is being updated by the click that opens it.
pub fn open(
    from: &Entity<TranscriptView>,
    overlays: &Entity<Overlays>,
    text: String,
    at: Point<Pixels>,
    window: &mut Window,
    cx: &mut App,
) {
    let menu = cx.new(|cx| SelectionMenu {
        from: from.clone(),
        text,
        at,
        focus: cx.focus_handle(),
    });
    overlays.update(cx, |overlays, cx| overlays.open_menu(&menu, window, cx));
}

impl SelectionMenu {
    fn row(
        &self,
        name: &'static str,
        shown: Icon,
        palette: Palette,
        cx: &mut Context<Self>,
        run: impl Fn(&Self, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        pressable(name, name)
            .w_full()
            .gap(px(8.0))
            .px(px(8.0))
            .py(px(5.0))
            .rounded(px(6.0))
            .text_size(px(sizes::S12))
            .text_color(palette.med())
            .hover(|row| row.bg(palette.srf()).text_color(palette.high()))
            .child(div().text_color(palette.ghost()).child(icon(shown, 11.0)))
            .child(label(name))
            .on_click(cx.listener(move |this, _, _, cx| {
                run(this, cx);
                cx.emit(DismissEvent);
            }))
    }

    /// A row that puts the text in the composer, with what it asks.
    fn asks(
        &self,
        name: &'static str,
        shown: Icon,
        words: (&'static str, &'static str),
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        self.row(name, shown, palette, cx, move |this, cx| {
            let text = format!("{}> {}{}", words.0, this.text, words.1);
            this.from.update(cx, |_, cx| cx.emit(Compose(text)));
        })
    }
}

impl Render for SelectionMenu {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let line = hsla(palette.theme.color.border.subtle);
        let separator = || div().h(px(1.0)).my(px(3.0)).bg(line);
        let mut quoted: String = self.text.chars().take(60).collect();
        if quoted.len() < self.text.len() {
            quoted.push('…');
        }
        let quoted = quoted.split_whitespace().collect::<Vec<_>>().join(" ");
        let head = div()
            .flex()
            .px(px(8.0))
            .pt(px(5.0))
            .pb(px(6.0))
            .mb(px(3.0))
            .border_b_1()
            .border_color(line)
            .text_size(px(sizes::S11))
            .font_weight(FontWeight::MEDIUM)
            .text_color(palette.ghost())
            .child(label(SharedString::from(format!("\"{quoted}\""))).cut());
        let within = window.viewport_size();
        let black = |alpha| gpui::black().opacity(alpha);
        div()
            .id("selection-menu")
            .track_focus(&self.focus)
            .occlude()
            .absolute()
            .left(self.at.x.min(within.width - px(WIDTH + 8.0)))
            .top(self.at.y.min(within.height - px(HEIGHT + 8.0)))
            .w(px(WIDTH))
            .p(px(4.0))
            .rounded(px(10.0))
            .border_1()
            .border_color(hsla(palette.theme.color.border.strong))
            .bg(hsla(palette.theme.color.surface.popover))
            .shadow(vec![
                cast(black(0.18), [0.0, 8.0], 24.0, 0.0),
                cast(black(0.10), [0.0, 2.0], 8.0, 0.0),
            ])
            .on_mouse_down_out(cx.listener(|_, _, _, cx| cx.emit(DismissEvent)))
            .on_action(cx.listener(|_, _: &Cancel, _, cx| cx.emit(DismissEvent)))
            .child(head)
            .child(self.row("Copy", Icon::Copy, palette, cx, |this, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(this.text.clone()));
            }))
            .child(separator())
            .child(self.asks(
                "Explain this",
                Icon::Sparkles,
                ("Explain the following:\n\n", ""),
                palette,
                cx,
            ))
            .child(self.asks("Ask about this", Icon::Help, ("", "\n\n"), palette, cx))
            .child(self.asks(
                "Summarize",
                Icon::Scissors,
                ("Summarize the following in one sentence:\n\n", ""),
                palette,
                cx,
            ))
            .child(separator())
            .child(
                self.row("Search online", Icon::Globe, palette, cx, |this, cx| {
                    let query = [("q", this.text.as_str())];
                    let url = url::Url::parse_with_params("https://www.google.com/search", query);
                    if let Ok(url) = url {
                        open_page(url.as_str(), cx);
                    }
                }),
            )
    }
}
