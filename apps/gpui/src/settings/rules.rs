//! Settings → Rules: `FLEET.md`, and the files that each agent reads itself.

use gpui::{
    div, prelude::*, px, relative, AnyElement, Context, Div, Entity, FontWeight, SharedString,
    Window,
};
use gpui_base::input::{InputEditorStyle, InputEvent, TextareaState};

use super::parts::{
    button, card, code, filled, heading, intro, line, medium, row, small_text, strong, value, Tone,
    Tones, RED,
};
use crate::assets::{mono, Icon};
use crate::state::AppState;
use crate::theme::{hsla, palette, Palette};
use crate::ui::field::{area, show_area};
use crate::ui::icon::icon;
use crate::ui::rich::{rich, Look};
use crate::ui::scroll::SmoothScroll;
use crate::ui::text::label;

const FILES: [(&str, &str); 4] = [
    (
        "AGENTS.md",
        "The cross-tool standard. Read by Codex, Kimi, OpenCode, and Antigravity (CLAUDE.md / \
         GEMINI.md fall back to it).",
    ),
    (
        "CLAUDE.md",
        "Claude Code's file. Read at the project root, nested dirs, and ~/.claude/CLAUDE.md.",
    ),
    (
        "GEMINI.md",
        "Gemini CLI's file. Read at the project root and ~/.gemini/GEMINI.md.",
    ),
    (
        ".github/copilot-instructions.md",
        "GitHub Copilot's repo-wide file. Path-specific rules go in \
         .github/instructions/*.instructions.md with an applyTo glob.",
    ),
];

pub struct Rules {
    state: Entity<AppState>,
    /// What the file holds. Nothing until it is read.
    saved: Option<SharedString>,
    /// It couldn't be read. It isn't taken for an empty one, which could be
    /// written over.
    has_failed: bool,
    /// What the user writes, while they do.
    draft: Option<Entity<TextareaState>>,
    is_saving: bool,
    error: Option<SharedString>,
    scroll: SmoothScroll,
}

impl Rules {
    pub fn new(state: Entity<AppState>, cx: &mut Context<Self>) -> Self {
        let mut page = Self {
            state,
            saved: None,
            has_failed: false,
            draft: None,
            is_saving: false,
            error: None,
            scroll: SmoothScroll::default(),
        };
        page.read(cx);
        page
    }

    fn read(&mut self, cx: &mut Context<Self>) {
        self.has_failed = false;
        let (client, runtime) = {
            let state = self.state.read(cx);
            (state.client.clone(), state.runtime.clone())
        };
        let asked = runtime.spawn(async move { client.fleet_rules().await });
        cx.spawn(async move |this, cx| {
            let read = asked.await;
            let _ = this.update(cx, |this, cx| {
                match read {
                    Ok(Ok(Some(rules))) => this.saved = Some(rules.into()),
                    _ => this.has_failed = true,
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        const HINT: &str =
            "e.g. Always summarize what each agent did before dispatching the next task.";
        let saved = self.saved.clone().unwrap_or_default();
        let draft = cx.new(|cx| area(window, cx).rows(10).placeholder(HINT));
        draft.update(cx, |draft, cx| {
            draft.set_value(saved, window, cx);
            draft.focus(window, cx);
        });
        cx.subscribe(&draft, |_, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        })
        .detach();
        self.draft = Some(draft);
        self.error = None;
        cx.notify();
    }

    fn cancel(&mut self, cx: &mut Context<Self>) {
        self.draft = None;
        self.error = None;
        cx.notify();
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        let Some(draft) = self.draft.clone() else {
            return;
        };
        self.is_saving = true;
        self.error = None;
        let sent = draft.read(cx).value();
        let rules = sent.to_string();
        let (client, runtime) = {
            let state = self.state.read(cx);
            (state.client.clone(), state.runtime.clone())
        };
        let asked = runtime.spawn(async move { client.set_fleet_rules(&rules).await });
        cx.spawn(async move |this, cx| {
            let saved = asked.await;
            let _ = this.update(cx, |this, cx| {
                this.is_saving = false;
                if let Ok(Ok(rules)) = saved {
                    this.saved = Some(rules.into());
                    // The user may have cancelled, and started another, or typed on.
                    if draft.read(cx).value() == sent {
                        this.draft.take_if(|open| *open == draft);
                    }
                } else if this.draft.as_ref() == Some(&draft) {
                    this.error = Some("Failed to save Fleet rules".into());
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// The file's name, and the way to change it.
    fn head(&self, palette: Palette, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let edits = match &self.saved {
            Some(saved) if self.draft.is_none() => Some(if saved.trim().is_empty() {
                "Add rules"
            } else {
                "Edit"
            }),
            _ => None,
        };
        let tone = |text, fill: f32| Tone {
            text,
            fill: filled(palette).opacity(fill),
            edge: line(palette),
        };
        let tones = Tones {
            rest: tone(palette.med(), 0.0),
            hovered: tone(palette.high(), 1.0),
        };
        let edit = edits.map(|name| {
            button(name, tones, 6.0, true, window, cx)
                .gap(px(5.0))
                .py(px(3.0))
                .px(px(10.0))
                .text_size(px(12.0))
                .font_weight(FontWeight::MEDIUM)
                .child(icon(Icon::Pencil, 12.0))
                .child(label(name))
                .on_click(cx.listener(|this, _, window, cx| this.edit(window, cx)))
        });
        div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(
                div()
                    .flex_none()
                    .text_color(palette.dim())
                    .child(icon(Icon::FileText, 14.0)),
            )
            .child(
                div()
                    .flex()
                    .font_family(mono(cx))
                    .text_size(px(13.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(palette.high())
                    .child(label("FLEET.md")),
            )
            .child(
                div()
                    .flex()
                    .font_family(mono(cx))
                    .text_size(px(11.0))
                    .text_color(palette.ghost())
                    .child(label("~/.fleetify/FLEET.md")),
            )
            .child(div().flex_1())
            .children(edit)
    }

    /// The field, and what is done with what is in it.
    fn editor(
        &self,
        draft: &Entity<TextareaState>,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        draft.update(cx, |draft, _| {
            draft.set_editor_style(InputEditorStyle {
                foreground: palette.high(),
                muted_foreground: palette.dim(),
                caret: palette.high(),
                selection: palette.fg(0.2),
                ..InputEditorStyle::default()
            });
        });
        let is_changed = Some(draft.read(cx).value()) != self.saved;
        let can_save = is_changed && !self.is_saving;
        let field = div()
            .w_full()
            .py(px(10.0))
            .px(px(12.0))
            .rounded(px(8.0))
            .border_1()
            .border_color(line(palette))
            .bg(palette.srf())
            .font_family(mono(cx))
            .text_size(px(12.5))
            .line_height(relative(1.55))
            .text_color(palette.high())
            .child(show_area(draft));
        let sized = |button: gpui::Stateful<Div>, weight| {
            button
                .py(px(6.0))
                .px(px(14.0))
                .text_size(px(12.5))
                .font_weight(weight)
        };
        let cancel = button("Cancel", Tones::still(palette), 7.0, true, window, cx);
        let cancel = sized(cancel, FontWeight::MEDIUM)
            .child(label("Cancel"))
            .on_click(cx.listener(|this, _, _, cx| this.cancel(cx)));
        let tones = if can_save {
            Tones::primary(palette)
        } else {
            Tones::steady(Tone {
                text: palette.dim(),
                fill: filled(palette),
                edge: gpui::transparent_black(),
            })
        };
        let save = button("Save", tones, 7.0, can_save, window, cx);
        let save = sized(save, FontWeight::SEMIBOLD)
            // It has no border today.
            .border_0()
            .child(label(if self.is_saving { "Saving…" } else { "Save" }))
            .when(can_save, |button| {
                button.on_click(cx.listener(|this, _, _, cx| this.save(cx)))
            });
        let error = self.error.clone().map(|why| {
            small_text(why, gpui::rgb(RED).into())
                .text_size(px(11.5))
                .into_any_element()
        });
        let buttons = div()
            .flex()
            .items_center()
            .justify_end()
            .gap(px(8.0))
            .child(cancel)
            .child(save);
        let mut parts = vec![field.into_any_element()];
        parts.extend(error);
        parts.push(buttons.into_any_element());
        parts
    }

    /// What the file says.
    fn preview(&self, palette: Palette, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let quiet = |text: &'static str| {
            small_text(text, palette.dim())
                .text_size(px(12.5))
                .into_any_element()
        };
        if self.has_failed {
            let error = hsla(palette.theme.color.error.text);
            let again = button("Retry", Tones::outline(palette), 8.0, true, window, cx);
            let again = medium(again).text_size(px(12.0)).child(label("Retry"));
            return div()
                .flex()
                .items_center()
                .gap(px(16.0))
                .child(
                    small_text("Couldn't read FLEET.md.", error)
                        .flex_1()
                        .min_w_0(),
                )
                .child(again.on_click(cx.listener(|this, _, _, cx| this.read(cx))))
                .into_any_element();
        }
        let Some(saved) = &self.saved else {
            return quiet("Loading…");
        };
        if saved.trim().is_empty() {
            return quiet(
                "No Fleet rules yet — add general instructions for how Fleet should orchestrate \
                 your agents.",
            );
        }
        // The end of the last line starts none.
        let shown = saved.strip_suffix('\n').unwrap_or(saved);
        let text = div()
            .py(px(10.0))
            .px(px(12.0))
            .font_family(mono(cx))
            .text_size(px(12.5))
            .line_height(relative(1.55))
            .text_color(palette.med())
            .child(rich(vec![(shown.to_owned().into(), Look::default())]));
        let area = self
            .scroll
            .area("rules", window, cx)
            .h_auto()
            .max_h(px(220.0))
            .child(text);
        self.scroll
            .with_thumb("rules-text", area, palette)
            .rounded(px(8.0))
            .bg(palette.srf())
            .into_any_element()
    }
}

impl Render for Rules {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let said = |text: &'static str| (SharedString::new_static(text), Look::default());
        let bold = |text: &'static str| (SharedString::new_static(text), strong(palette));
        let fleet = intro(
            vec![
                bold("FLEET.md"),
                said(
                    " holds your general rules for Fleet itself — the orchestration layer that \
                     routes, dispatches, and coordinates your agents. It lives at ",
                ),
                (SharedString::new_static("~/.fleetify/FLEET.md"), code(cx)),
                said(" and applies across every project. Edit it right here."),
            ],
            palette,
        );
        let agents = intro(
            vec![
                said(
                    "Each CLI agent also reads its own rule file from the project (or your home \
                     dir). Drop one at the project root and every run inside that folder picks it \
                     up automatically — or author them per-provider, global or per-folder, from ",
                ),
                bold("Library → Rules"),
                said("."),
            ],
            palette,
        );
        let head = self.head(palette, window, cx);
        let body = match self.draft.clone() {
            Some(draft) => self.editor(&draft, palette, window, cx),
            None => vec![self.preview(palette, window, cx)],
        };
        let file = card(palette).child(
            div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .py(px(13.0))
                .px(px(14.0))
                .child(head)
                .children(body),
        );
        let last = FILES.len() - 1;
        let files = FILES.iter().enumerate().map(|(nth, (name, about))| {
            let row = row(*name)
                .about(*about)
                .control(value("Auto-detected", palette));
            if nth == last {
                row.last()
            } else {
                row
            }
        });
        div()
            .child(heading("Fleet rules", palette))
            .child(fleet)
            .child(file)
            .child(heading("Per-agent rule files", palette))
            .child(agents)
            .child(card(palette).children(files))
    }
}
