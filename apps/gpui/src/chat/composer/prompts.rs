//! The saved prompts, to search and to send one (`prompts-picker.tsx`).

use std::cell::Cell;
use std::rc::Rc;

use fleetify_client::protocol::SavedPrompt;
use fleetify_viewmodel::chat::saved_prompts::{badge, Prompts};
use gpui::{
    canvas, div, prelude::*, px, App, Context, DismissEvent, Div, Entity, EventEmitter,
    FocusHandle, Focusable, FontWeight, MouseButton, Role, SharedString, Stateful, WeakEntity,
    Window,
};
use gpui_base::input::{Enter, Escape, InputEvent, InputState, MoveDown, MoveUp};

use super::help::{behind, card, close};
use super::Composer;
use crate::assets::{mono, Icon};
use crate::state::AppState;
use crate::theme::{hsla, palette, Palette};
use crate::ui::field::{field, show};
use crate::ui::icon::icon;
use crate::ui::scroll::SmoothScroll;
use crate::ui::text::label;

const WIDTH: f32 = 560.0;
/// The most it takes of the window's height.
const SHARE: f32 = 0.7;

pub struct PromptsDialog {
    composer: WeakEntity<Composer>,
    prompts: Prompts,
    field: Entity<InputState>,
    list: SmoothScroll,
    /// The lit row is to be brought in sight.
    reveals: Rc<Cell<bool>>,
}

impl EventEmitter<DismissEvent> for PromptsDialog {}

impl Focusable for PromptsDialog {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.field.focus_handle(cx)
    }
}

/// Opens it over the window. What is picked goes out from `composer`.
pub(super) fn open(
    state: &Entity<AppState>,
    composer: WeakEntity<Composer>,
    window: &mut Window,
    cx: &mut App,
) {
    let (client, runtime) = {
        let state = state.read(cx);
        (state.client.clone(), state.runtime.clone())
    };
    let read = runtime.spawn(async move { client.saved_prompts().await });
    let dialog = cx.new(|cx| {
        let field = field("Search prompts by name…", window, cx);
        cx.subscribe(&field, |this: &mut PromptsDialog, field, event, cx| {
            if matches!(event, InputEvent::Change) {
                this.prompts.find(&field.read(cx).value());
                this.reveals.set(true);
                cx.notify();
            }
        })
        .detach();
        cx.spawn(async move |this, cx| {
            let Ok(read) = read.await else { return };
            let _ = this.update(cx, |this: &mut PromptsDialog, cx| {
                this.prompts.take(read.map_err(|why| why.to_string()));
                cx.notify();
            });
        })
        .detach();
        PromptsDialog {
            composer,
            prompts: Prompts::default(),
            field,
            list: SmoothScroll::default(),
            reveals: Rc::default(),
        }
    });
    let overlays = state.read(cx).overlays.clone();
    overlays.update(cx, |over, cx| over.open_dialog(&dialog, window, cx));
}

impl PromptsDialog {
    fn step(&mut self, down: bool, cx: &mut Context<Self>) {
        self.prompts.step(down);
        self.reveals.set(true);
        cx.notify();
    }

    /// Closes the dialog and sends `prompt`.
    fn send(&self, prompt: SavedPrompt, window: &mut Window, cx: &mut Context<Self>) {
        cx.emit(DismissEvent);
        let composer = self.composer.clone();
        // The dialog is gone by then, and the keyboard back.
        window.defer(cx, move |window, cx| {
            let _ = composer.update(cx, |composer, cx| {
                composer.send_prompt(&prompt, window, cx);
            });
        });
    }

    fn top(&self, palette: Palette, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.0))
            .py(px(10.0))
            .px(px(12.0))
            .border_b_1()
            .border_color(hsla(palette.theme.color.border.subtle))
            .text_color(palette.dim())
            .child(icon(Icon::Search, 15.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(14.0))
                    .text_color(palette.high())
                    .child(show(&self.field, palette, cx)),
            )
            .child(close(palette, cx))
    }

    fn row(
        &self,
        nth: usize,
        prompt: &SavedPrompt,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let is_on = nth == self.prompts.on();
        let own = prompt.clone();
        let badge = div()
            .flex_none()
            .py(px(1.0))
            .px(px(5.0))
            .rounded(px(4.0))
            .bg(palette.srf())
            .text_size(px(9.5))
            .font_weight(FontWeight::BOLD)
            .text_color(palette.med())
            .child(label(badge(prompt)).spacing(0.04));
        let title = div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(
                div()
                    .flex()
                    .min_w_0()
                    .text_size(px(13.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(palette.high())
                    .child(label(prompt.name.clone()).cut()),
            )
            .child(
                div()
                    .flex_none()
                    .font_family(mono(cx))
                    .text_size(px(10.5))
                    .text_color(palette.ghost())
                    .child(label(prompt.slug.clone())),
            )
            .child(badge);
        let about = prompt.description.clone();
        let about = about.filter(|about| !about.is_empty()).map(|about| {
            div()
                .flex()
                .mt(px(2.0))
                .text_size(px(11.5))
                .text_color(palette.dim())
                .child(label(about).cut())
        });
        div()
            .id(SharedString::from(&prompt.id))
            .role(Role::ListBoxOption)
            .aria_label(prompt.name.clone())
            .aria_selected(is_on)
            .relative()
            .flex()
            .flex_none()
            .items_start()
            .gap(px(9.0))
            .py(px(8.0))
            .px(px(10.0))
            .rounded(px(8.0))
            .cursor_pointer()
            .when(is_on, |row| row.bg(palette.srf()).child(self.revealing(cx)))
            .when(!is_on, |row| {
                row.on_mouse_move(cx.listener(move |this, _, _, cx| {
                    this.prompts.light(nth);
                    cx.notify();
                }))
            })
            // The keyboard stays in the field.
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .on_click(cx.listener(move |this, _, window, cx| {
                this.send(own.clone(), window, cx);
            }))
            .child(
                div()
                    .flex_none()
                    .mt(px(2.0))
                    .text_color(palette.dim())
                    .child(icon(Icon::FileText, 14.0)),
            )
            .child(div().flex_1().min_w_0().child(title).children(about))
    }

    /// Brings the row in sight, once where it is is known.
    fn revealing(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (reveals, list, view) = (self.reveals.clone(), self.list.clone(), cx.entity());
        canvas(
            move |bounds, window, cx| {
                if reveals.take() && list.reveal(bounds) {
                    window.defer(cx, move |_, cx| view.update(cx, |_, cx| cx.notify()));
                }
            },
            |_, (), _, _| {},
        )
        .absolute()
        .inset_0()
    }
}

impl Render for PromptsDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let rows = self.prompts.rows().enumerate();
        let rows: Vec<_> = rows
            .map(|(nth, prompt)| self.row(nth, prompt, palette, cx))
            .collect();
        let says = self.prompts.says().map(|says| {
            div()
                .flex()
                .justify_center()
                .py(px(28.0))
                .px(px(16.0))
                .text_size(px(12.5))
                .text_color(palette.low())
                .child(label(says).cut())
        });
        let area = self
            .list
            .area("prompts", window, cx)
            .role(Role::ListBox)
            .min_h_0()
            .child(div().p(px(6.0)).children(rows).children(says));
        let area = self
            .list
            .with_thumb("prompts", area, palette)
            .flex()
            .flex_col()
            .min_h_0();
        let card = card("Saved prompts", WIDTH, SHARE, palette, window)
            .child(self.top(palette, cx))
            .child(area);
        behind(card, window, cx)
            .capture_action(cx.listener(|this, _: &Enter, window, cx| {
                cx.stop_propagation();
                if let Some(prompt) = this.prompts.picked().cloned() {
                    this.send(prompt, window, cx);
                }
            }))
            .capture_action(cx.listener(|this, _: &MoveUp, _, cx| {
                cx.stop_propagation();
                this.step(false, cx);
            }))
            .capture_action(cx.listener(|this, _: &MoveDown, _, cx| {
                cx.stop_propagation();
                this.step(true, cx);
            }))
            .capture_action(cx.listener(|_, _: &Escape, _, cx| {
                cx.stop_propagation();
                cx.emit(DismissEvent);
            }))
    }
}
