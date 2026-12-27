//! ssh's questions over everything else (`remote/remote-prompt-dialog.tsx`).

use fleetify_viewmodel::remote::Asked;
use gpui::{
    div, prelude::*, px, relative, AnyElement, App, Context, DismissEvent, Entity, EventEmitter,
    FocusHandle, Focusable, KeyDownEvent, Window,
};
use gpui_base::input::{InputEvent, InputState};

use super::RemoteServers;
use crate::assets::mono;
use crate::overlays::Overlays;
use crate::shell::Cancel;
use crate::theme::{palette, Palette};
use crate::ui::dialog::{agreeing, boxed, button, buttons, coming_in, panel, scrim, text_width};
use crate::ui::field;
use crate::ui::rich::{rich, Look, Wrap};
use crate::ui::text::{label, paragraph};

/// Asks them, one at a time.
pub struct Prompts {
    servers: Entity<RemoteServers>,
    overlays: Entity<Overlays>,
    /// The question that shows.
    asks: Option<(String, Entity<Prompt>)>,
}

impl Prompts {
    pub fn new(
        servers: Entity<RemoteServers>,
        overlays: Entity<Overlays>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe_in(&servers, window, Self::follow).detach();
        Self {
            servers,
            overlays,
            asks: None,
        }
    }

    fn follow(
        &mut self,
        servers: Entity<RemoteServers>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let known = servers.read(cx).known();
        let next = known.prompt();
        if next.map(|prompt| &prompt.id) == self.asks.as_ref().map(|(id, _)| id) {
            return;
        }
        let next = next.map(|prompt| {
            let server = known.get(&prompt.connection_id);
            let name = server.map(|server| &*server.setup.name);
            (prompt.id.clone(), Asked::of(prompt, name))
        });
        // It was answered, or ssh no longer waits.
        if let Some((_, before)) = self.asks.take() {
            before.update(cx, |_, cx| cx.emit(DismissEvent));
        }
        let Some((id, asked)) = next else { return };
        let prompt = cx.new(|cx| Prompt::new(servers, id.clone(), asked, window, cx));
        cx.subscribe(&prompt, |this, closed, _: &DismissEvent, cx| {
            // The user closed it, which is an answer too.
            let closes = this.asks.take_if(|(_, prompt)| *prompt == closed);
            if let Some((id, _)) = closes {
                this.servers
                    .update(cx, |servers, cx| servers.answer(&id, None, cx));
            }
        })
        .detach();
        self.overlays
            .update(cx, |overlays, cx| overlays.open_dialog(&prompt, window, cx));
        self.asks = Some((id, prompt));
    }
}

struct Prompt {
    servers: Entity<RemoteServers>,
    id: String,
    asked: Asked,
    /// Where the answer is typed. Nothing else has it.
    field: Option<Entity<InputState>>,
    agree: FocusHandle,
    cancel: FocusHandle,
}

impl EventEmitter<DismissEvent> for Prompt {}

impl Focusable for Prompt {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match &self.field {
            Some(field) => field.read(cx).focus_handle(cx),
            None => self.cancel.clone(),
        }
    }
}

impl Prompt {
    fn new(
        servers: Entity<RemoteServers>,
        id: String,
        asked: Asked,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let field = match &asked {
            Asked::Trust { .. } => None,
            Asked::Answer { is_secret, .. } => {
                let field = field::field("", window, cx);
                field.update(cx, |field, cx| field.set_masked(*is_secret, window, cx));
                cx.subscribe(&field, |this, _, event, cx| {
                    if let InputEvent::PressEnter { .. } = event {
                        this.agree(cx);
                    }
                })
                .detach();
                Some(field)
            }
        };
        Self {
            servers,
            id,
            asked,
            field,
            agree: cx.focus_handle().tab_stop(true),
            cancel: cx.focus_handle().tab_stop(true),
        }
    }

    /// Answers, which closes this.
    fn agree(&mut self, cx: &mut Context<Self>) {
        let answer = match &self.field {
            Some(field) => field.read(cx).value().to_string(),
            None => "yes".to_owned(),
        };
        self.servers.update(cx, |servers, cx| {
            servers.answer(&self.id, Some(answer), cx);
        });
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // Trusting a server takes a press on its button.
        let on_button = self.cancel.is_focused(window) || self.agree.is_focused(window);
        if event.keystroke.key == "enter" && !on_button && self.field.is_some() {
            cx.stop_propagation();
            self.agree(cx);
        }
    }

    /// What a server's key is known by.
    fn key(&self, palette: Palette, window: &Window, cx: &App) -> Option<AnyElement> {
        const PAD: [f32; 3] = [8.0, 10.0, 7.0];
        let Asked::Trust { name, key, .. } = &self.asked else {
            return None;
        };
        if key.is_empty() {
            return None;
        }
        let name = name.clone().map(|name| {
            div()
                .flex()
                .mb(px(4.0))
                .text_size(px(11.0))
                .text_color(palette.dim())
                .child(label(name))
        });
        let within = text_width(window) - px(2.0 * (1.0 + PAD[1]));
        let key = rich(vec![(key.clone().into(), Look::default())])
            .wrap(Wrap::Letters)
            .within(within);
        let key = div()
            .font_family(mono(cx))
            .text_size(px(11.5))
            .line_height(relative(1.5))
            .text_color(palette.high())
            .child(key);
        let shown = boxed(PAD, palette).children(name).child(key);
        Some(shown.into_any_element())
    }
}

impl Render for Prompt {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let (title, question, agree, note) = match &self.asked {
            Asked::Trust { question, .. } => (
                "Trust this server?".to_owned(),
                question.clone(),
                "Trust and connect",
                None,
            ),
            Asked::Answer {
                title,
                question,
                note,
                ..
            } => (title.clone(), question.clone(), "Connect", *note),
        };
        let field = self.field.clone().map(|field| {
            boxed([7.0, 10.0, 7.0], palette)
                .text_size(px(12.5))
                .text_color(palette.high())
                .child(field::show(&field, palette, cx))
                .into_any_element()
        });
        let within = text_width(window);
        let note = note.map(|note| {
            div()
                .mt(px(10.0))
                .text_size(px(11.5))
                .line_height(relative(1.5))
                .text_color(palette.dim())
                .child(paragraph(note).within(within))
                .into_any_element()
        });
        let agree = button("agree", &agree.into(), &self.agree, window, cx)
            .on_click(cx.listener(|this, _, _, cx| this.agree(cx)));
        let cancel = button("cancel", &"Cancel".into(), &self.cancel, window, cx)
            .on_click(cx.listener(|_, _, _, cx| cx.emit(DismissEvent)));
        let buttons = buttons(Some(cancel), agreeing(agree, palette)).into_any_element();
        let key = self.key(palette, window, cx);
        let content = [key, field, note, Some(buttons)];
        let content = content.into_iter().flatten().collect();
        // A press beside it doesn't throw away what was typed.
        coming_in(
            scrim(panel(
                title.into(),
                Some(question.into()),
                content,
                window,
                cx,
            ))
            .on_key_down(cx.listener(Self::on_key))
            .on_action(cx.listener(|_, _: &Cancel, _, cx| cx.emit(DismissEvent))),
        )
    }
}
