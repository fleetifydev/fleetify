//! The user's own key for a provider that writes down speech.

use std::time::Duration;

use fleetify_desktop::voice;
use fleetify_host::provider_changes::NOT_SAVED;
use fleetify_viewmodel::settings::voice::Provider;
use gpui::{
    div, prelude::*, px, Context, Div, Entity, Focusable, FontWeight, SharedString, Task, Window,
};
use gpui_base::input::{InputEvent, InputState};
use tokio::runtime::Handle;

use super::kit::{delete, ghost, key_row, said};
use crate::assets::{mono, Icon};
use crate::settings::parts::{button, line, Tone, Tones, RED};
use crate::settings::providers::kit::{clear, secret, typed, why};
use crate::theme::{hsla, palette, Palette};
use crate::ui::field;
use crate::ui::icon::icon;
use crate::ui::text::label;

pub struct VoiceKey {
    runtime: Handle,
    provider: Provider,
    /// Enough of the saved one to know it by, or that there is none. Nothing
    /// until it was looked for.
    saved: Option<Option<SharedString>>,
    field: Entity<InputState>,
    is_editing: bool,
    is_saving: bool,
    error: Option<SharedString>,
    /// What was done, for a moment.
    done: Option<(&'static str, Task<()>)>,
}

impl VoiceKey {
    pub fn new(
        runtime: Handle,
        provider: Provider,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let hint = format!("Paste {} API key…", provider.name());
        let field = secret(hint, window, cx);
        cx.subscribe_in(&field, window, |this, _, event, window, cx| match event {
            InputEvent::PressEnter { .. } => this.save(window, cx),
            InputEvent::Change => {
                this.error = None;
                cx.notify();
            }
            _ => {}
        })
        .detach();
        let read = runtime.spawn_blocking(move || voice::byok_preview(provider.id()));
        cx.spawn(async move |this, cx| {
            let saved = read.await.unwrap_or_default();
            let _ = this.update(cx, |this, cx| {
                // One that was saved meanwhile is the newer one.
                this.saved.get_or_insert(saved.map(SharedString::from));
                cx.notify();
            });
        })
        .detach();
        Self {
            runtime,
            provider,
            saved: None,
            field,
            is_editing: false,
            is_saving: false,
            error: None,
            done: None,
        }
    }

    /// Shows the saved key again, not the field for another one.
    pub fn stop_editing(&mut self, cx: &mut Context<Self>) {
        self.is_editing = false;
        self.error = None;
        cx.notify();
    }

    fn edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.is_editing = true;
        self.error = None;
        self.field.focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let key = typed(&self.field, cx);
        if !key.is_empty() {
            self.set(key, window, cx);
        }
    }

    /// Saves `key`, or deletes the saved one where it is empty.
    fn set(&mut self, key: String, window: &mut Window, cx: &mut Context<Self>) {
        const SHOWS: Duration = Duration::from_secs(2);
        if self.is_saving {
            return;
        }
        self.is_saving = true;
        self.error = None;
        let provider = self.provider.id();
        let done = if key.is_empty() {
            "Key removed"
        } else {
            "Key saved"
        };
        let set = self.runtime.spawn_blocking(move || {
            let answer = voice::set_byok_key(provider, &key);
            (answer, voice::byok_preview(provider))
        });
        cx.spawn_in(window, async move |this, cx| {
            let (answer, saved) = set.await.unwrap_or_default();
            let _ = this.update_in(cx, |this, window, cx| {
                this.is_saving = false;
                if answer["ok"] == true {
                    this.saved = Some(saved.map(SharedString::from));
                    this.is_editing = false;
                    clear(&this.field, window, cx);
                    let forget = cx.spawn(async move |this, cx| {
                        cx.background_executor().timer(SHOWS).await;
                        let _ = this.update(cx, |this, cx| {
                            this.done = None;
                            cx.notify();
                        });
                    });
                    this.done = Some((done, forget));
                } else {
                    this.error = Some(why(&answer, NOT_SAVED));
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// The saved key, and what can be done with it.
    fn kept(
        &self,
        saved: Option<SharedString>,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let row = key_row(palette);
        let Some(saved) = saved else {
            // Not looked for yet: as high as what comes.
            return row.child(div().h(px(24.0)));
        };
        let edit = ghost("Edit", palette, window, cx)
            .child(label("Edit"))
            .on_click(cx.listener(|this, _, window, cx| this.edit(window, cx)));
        let remove = delete("Remove", window, cx)
            .child(icon(Icon::Trash2, 11.0))
            .child(label("Remove"))
            .on_click(cx.listener(|this, _, window, cx| {
                this.set(String::new(), window, cx);
            }));
        row.child(
            div()
                .flex()
                .flex_1()
                .min_w_0()
                .font_family(mono(cx))
                .text_size(px(12.5))
                .text_color(palette.high())
                .child(label(saved).spacing(0.04).cut()),
        )
        .child(edit)
        .child(remove)
    }

    /// The field for a key, which may be to replace the saved one.
    fn asked(
        &self,
        saved: Option<SharedString>,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let can_save = !self.is_saving && !typed(&self.field, cx).is_empty();
        let tones = if can_save {
            Tones::steady(Tone {
                text: hsla(palette.theme.color.surface.card),
                fill: palette.high(),
                edge: palette.high(),
            })
        } else {
            Tones::steady(Tone {
                text: palette.dim(),
                fill: palette.high().opacity(0.0),
                edge: line(palette),
            })
        };
        let save = button("Save", tones, 6.0, can_save, window, cx)
            .h(px(26.0))
            .px(px(12.0))
            .text_size(px(12.0))
            .font_weight(FontWeight::SEMIBOLD)
            .child(label("Save"))
            .when(can_save, |button| {
                button.on_click(cx.listener(|this, _, window, cx| this.save(window, cx)))
            });
        let cancel = self.is_editing.then(|| {
            ghost("Cancel", palette, window, cx)
                .child(label("Cancel"))
                .on_click(cx.listener(|this, _, window, cx| {
                    clear(&this.field, window, cx);
                    this.stop_editing(cx);
                }))
        });
        let replaces = saved.filter(|_| self.is_editing).map(|saved| {
            div()
                .flex()
                .gap(px(3.0))
                .text_size(px(11.5))
                .text_color(palette.dim())
                .child(label("Replacing"))
                .child(
                    div()
                        .flex()
                        .font_family(mono(cx))
                        .text_color(palette.high())
                        .child(label(saved)),
                )
        });
        let hint = palette.high().opacity(0.5);
        let field = div()
            .flex_1()
            .min_w_0()
            .text_size(px(12.5))
            .text_color(palette.high())
            .cursor_text()
            .child(field::hinted(&self.field, hint, palette, cx));
        div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .children(replaces)
            .child(key_row(palette).child(field).child(save).children(cancel))
    }
}

impl Render for VoiceKey {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        /// `rgb(72 199 142)`
        const GREEN: u32 = 0x48_c7_8e;
        let palette = palette(window, cx);
        let body = match self.saved.clone() {
            None => self.kept(None, palette, window, cx),
            Some(Some(saved)) if !self.is_editing => self.kept(Some(saved), palette, window, cx),
            Some(saved) => self.asked(saved, palette, window, cx),
        };
        let done = self.done.as_ref().map(|(done, _)| said(*done, GREEN));
        let error = self.error.clone().map(|why| said(why, RED));
        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(body)
            .children(error.or(done))
    }
}
