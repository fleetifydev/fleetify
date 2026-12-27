//! Writing a prompt, a skill, a subagent or a template, and changing one
//! (`library/create-item-dialog.tsx`).

use fleetify_client::protocol::{LibraryDraft, LibraryItem, LibraryKind};
use fleetify_viewmodel::library::{agents_for, cut_about, name_of_file, ItemForm, LONGEST_ABOUT};
use gpui::{
    div, prelude::*, px, App, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable,
    FontWeight, Window,
};
use gpui_base::input::InputState;

use super::agents::AgentSelect;
use super::files::pick_file;
use super::kit::{
    body_look, dialog, leading, limit, named, show_field, text_field, Editor, Parts, Saver, KEEPS,
};
use super::names::NameFields;
use super::store::LibraryStore;
use crate::assets::Icon;
use crate::settings::parts::line;
use crate::settings::tools::press;
use crate::state::AppState;
use crate::theme::{palette, Palette};
use crate::ui::body::{BodyField, Written};
use crate::ui::icon::icon;
use crate::ui::text::label;

pub struct ItemDialog {
    state: Entity<AppState>,
    /// As it was at first.
    first: ItemForm,
    names: Entity<NameFields>,
    about: Entity<InputState>,
    /// The agents, for the kinds that are for some only.
    agents: Option<Entity<AgentSelect>>,
    body: Entity<BodyField>,
    /// Whether the system's window is open.
    is_picking: bool,
    saver: Saver,
    focus: FocusHandle,
}

/// What an item is called in the dialog's title.
fn title(kind: LibraryKind) -> &'static str {
    match kind {
        LibraryKind::Prompt => "Prompt",
        LibraryKind::Skill => "Skill",
        LibraryKind::Hook => "Hook",
        LibraryKind::Template => "Template",
        LibraryKind::Subagent => "Subagent",
        LibraryKind::Rule => "Rule",
    }
}

impl EventEmitter<DismissEvent> for ItemDialog {}

impl Focusable for ItemDialog {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.names.focus_handle(cx)
    }
}

impl Editor for ItemDialog {
    fn kind(&self) -> &'static str {
        title(self.first.kind)
    }

    fn saver(&mut self) -> &mut Saver {
        &mut self.saver
    }

    fn is_ready(&self, cx: &App) -> bool {
        self.filled(cx).is_ready()
    }

    fn is_changed(&self, cx: &App) -> bool {
        self.filled(cx) != self.first
    }

    fn draft(&self, cx: &App) -> LibraryDraft {
        self.filled(cx).draft()
    }
}

impl ItemDialog {
    /// For a new one of this kind, or to change `item`.
    pub fn new(
        state: Entity<AppState>,
        store: Entity<LibraryStore>,
        kind: LibraryKind,
        item: Option<&LibraryItem>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        const LINES: u8 = 8;
        let first = item.map_or_else(|| ItemForm::new(kind), ItemForm::of);
        let hint = format!("My {}", title(kind).to_lowercase());
        let names = cx.new(|cx| NameFields::new(hint, &first.names, first.is_saved, window, cx));
        let hint = match kind {
            LibraryKind::Skill => "What this skill does and when to use it",
            LibraryKind::Subagent => "What this agent does and when to delegate to it",
            _ => "",
        };
        let about = text_field(hint, &first.about, window, cx);
        if first.needs_about() {
            limit(&about, |text| cut_about(text).to_owned(), window, cx);
        }
        let offered = agents_for(kind);
        let agents = (!offered.is_empty()).then(|| {
            let picked = first.agents.clone();
            cx.new(|_| AgentSelect::new(state.clone(), offered, picked))
        });
        let body = cx.new(|cx| BodyField::new(body_look(LINES), window, cx));
        cx.observe(&names, |_, _, cx| cx.notify()).detach();
        if let Some(agents) = &agents {
            cx.observe(agents, |_, _, cx| cx.notify()).detach();
        }
        cx.subscribe(&body, |_, _, _: &Written, cx| cx.notify())
            .detach();
        Self {
            state,
            first,
            names,
            about,
            agents,
            body,
            is_picking: false,
            saver: Saver::new(store, item.map(|item| item.id.clone())),
            focus: cx.focus_handle(),
        }
    }

    /// The form as it is filled in now.
    fn filled(&self, cx: &App) -> ItemForm {
        let agents = self.agents.as_ref();
        ItemForm {
            names: self.names.read(cx).names(cx),
            about: self.about.read(cx).value().to_string(),
            agents: agents
                .map(|agents| agents.read(cx).picked().to_vec())
                .unwrap_or_default(),
            body: self.body.read(cx).text(cx),
            ..self.first.clone()
        }
    }

    /// Takes what a file says, and its name where there is none yet.
    fn import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_picking {
            return;
        }
        self.is_picking = true;
        let picked = pick_file(self.saver.store.read(cx).runtime(), cx);
        cx.spawn_in(window, async move |this, cx| {
            let picked = picked.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.is_picking = false;
                match picked {
                    Ok(Some(file)) => {
                        let text = file.text();
                        this.body
                            .update(cx, |body, cx| body.write(text, window, cx));
                        this.names.update(cx, |names, cx| {
                            if names.names(cx).name.trim().is_empty() {
                                names.rename(name_of_file(&file.name), window, cx);
                            }
                        });
                    }
                    Ok(None) => {}
                    Err(why) => this.state.read(cx).overlays.clone().update(cx, |all, cx| {
                        all.tell("Couldn't read the file", why, window, cx);
                    }),
                }
            });
        })
        .detach();
    }

    fn body(&self, palette: Palette, window: &mut Window, cx: &mut Context<Self>) -> gpui::Div {
        let import = press("Import from file", [6.0, 1.0], true, window, cx)
            .gap(px(5.0))
            .py(px(3.0))
            .px(px(9.0))
            .border_1()
            .border_color(line(palette))
            .text_size(px(11.5))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(palette.med())
            .child(icon(Icon::Upload, 12.0))
            .child(label("Import from file"))
            .on_click(cx.listener(|this, _, window, cx| this.import(window, cx)));
        div()
            .child(div().flex().justify_end().mb(px(11.0)).child(import))
            .child(self.body.clone())
    }
}

impl Render for ItemDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let first = &self.first;
        let about_hint = if first.needs_about() {
            format!("required · injected into frontmatter (≤{LONGEST_ABOUT})")
        } else {
            "optional".to_owned()
        };
        let body_hint = match first.kind {
            _ if first.is_saved => KEEPS,
            LibraryKind::Skill => {
                "SKILL.md content. Frontmatter is optional — name + description are set for you."
            }
            LibraryKind::Subagent => {
                "The agent's system prompt. Frontmatter is optional — name + description are \
                 set for you."
            }
            LibraryKind::Template => "The system prompt for this agent preset.",
            _ => "The reusable prompt text. Available to every agent.",
        };
        let about = show_field(&self.about, false, None, palette, cx);
        let about = named("Description", about_hint, about, palette);
        let agents = self
            .agents
            .clone()
            .map(|agents| named("Providers", "where this materializes", agents, palette));
        let body = self.body(palette, window, cx);
        let parts = Parts::default()
            .child(self.names.clone())
            .child(leading(about, self.about.focus_handle(cx)))
            .children(agents)
            .child(named("Body", body_hint, body, palette));
        let focus = self.focus.clone();
        dialog(self, 560.0, &focus, parts, window, cx)
    }
}
