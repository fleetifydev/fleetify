//! Writing a rule, and changing one (`library/rule-form.tsx`).

use fleetify_client::protocol::{LibraryDraft, LibraryItem, LibraryKind, RuleFormat};
use fleetify_viewmodel::library::{agents_for, RuleForm};
use gpui::{
    div, prelude::*, px, App, Context, DismissEvent, Div, Entity, EventEmitter, FocusHandle,
    Focusable, FontWeight, Role, Window,
};
use gpui_base::input::InputState;

use super::agents::AgentSelect;
use super::kit::{
    body_look, dialog, high, leading, named, remark, show_field, text_field, Editor, Parts, Saver,
    KEEPS,
};
use super::names::NameFields;
use super::scope::ScopeBar;
use super::store::LibraryStore;
use crate::settings::parts::line;
use crate::settings::tools::press;
use crate::state::AppState;
use crate::theme::{palette, Palette};
use crate::ui::body::{BodyField, Written};
use crate::ui::text::label;

const FORMATS: [(RuleFormat, &str); 2] = [
    (RuleFormat::General, "General"),
    (RuleFormat::Copilot, "GitHub Copilot CLI"),
];

pub struct RuleDialog {
    /// As it was at first.
    first: RuleForm,
    format: RuleFormat,
    scope: Entity<ScopeBar>,
    names: Entity<NameFields>,
    agents: Entity<AgentSelect>,
    about: Entity<InputState>,
    globs: Entity<InputState>,
    body: Entity<BodyField>,
    saver: Saver,
    focus: FocusHandle,
}

impl EventEmitter<DismissEvent> for RuleDialog {}

impl Focusable for RuleDialog {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.names.focus_handle(cx)
    }
}

impl Editor for RuleDialog {
    fn kind(&self) -> &'static str {
        "Rule"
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

impl RuleDialog {
    /// For a new one, or to change `item`.
    pub fn new(
        state: Entity<AppState>,
        store: Entity<LibraryStore>,
        item: Option<&LibraryItem>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        const LINES: u8 = 7;
        const HOME: &str = "Writes to your home rule files (~/.claude/CLAUDE.md, …).";
        const GLOBS: &str = "**/*.ts,**/*.tsx — blank = repo-wide copilot-instructions.md";
        let first = item.map(RuleForm::of).unwrap_or_default();
        let scope =
            cx.new(|_| ScopeBar::new(state.clone(), first.scope, first.folder.clone(), Some(HOME)));
        let names = cx
            .new(|cx| NameFields::new("My rule".into(), &first.names, first.is_saved, window, cx));
        let offered = agents_for(LibraryKind::Rule);
        let agents = cx.new(|_| AgentSelect::new(state, offered, first.agents.clone()));
        let body = cx.new(|cx| BodyField::new(body_look(LINES), window, cx));
        cx.observe(&scope, |_, _, cx| cx.notify()).detach();
        cx.observe(&names, |_, _, cx| cx.notify()).detach();
        cx.observe(&agents, |_, _, cx| cx.notify()).detach();
        cx.subscribe(&body, |_, _, _: &Written, cx| cx.notify())
            .detach();
        Self {
            format: first.format,
            scope,
            names,
            agents,
            about: text_field("What this rule covers", &first.about, window, cx),
            globs: text_field(GLOBS, &first.globs, window, cx),
            body,
            first,
            saver: Saver::new(store, item.map(|item| item.id.clone())),
            focus: cx.focus_handle(),
        }
    }

    /// The form as it is filled in now.
    fn filled(&self, cx: &App) -> RuleForm {
        let scope = self.scope.read(cx);
        RuleForm {
            is_saved: self.first.is_saved,
            format: self.format,
            scope: scope.scope,
            folder: scope.folder.clone(),
            names: self.names.read(cx).names(cx),
            agents: self.agents.read(cx).picked().to_vec(),
            about: self.about.read(cx).value().to_string(),
            globs: self.globs.read(cx).value().to_string(),
            body: self.body.read(cx).text(cx),
        }
    }

    /// For whom it is: the agents with a file of rules, or the one that has
    /// several.
    fn tabs(&self, palette: Palette, window: &mut Window, cx: &mut Context<Self>) -> Div {
        const UNDER: f32 = 2.0;
        let tabs = FORMATS.map(|(format, name)| {
            let is_on = format == self.format;
            let (weight, text, edge) = if is_on {
                (FontWeight::SEMIBOLD, palette.high(), palette.high())
            } else {
                let none = gpui::transparent_black();
                (FontWeight::MEDIUM, palette.med(), none)
            };
            press(name, [0.0, 0.0], true, window, cx)
                .role(Role::Tab)
                .aria_selected(is_on)
                .py(px(8.0))
                .px(px(12.0))
                .border_b(px(UNDER))
                .border_color(edge)
                .font_weight(weight)
                .text_color(text)
                .child(high(18.75, label(name), palette))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.format = format;
                    cx.notify();
                }))
        });
        let line = div()
            .absolute()
            .bottom_0()
            .left_0()
            .right_0()
            .h(px(1.0))
            .bg(line(palette));
        div()
            .relative()
            .flex()
            .gap(px(2.0))
            .text_size(px(12.5))
            // Under the tabs, whose own line covers it.
            .child(line)
            .children(tabs)
    }
}

impl Render for RuleDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        const LOOSE: &str = "Path rules are repo-relative — pick Folder scope, or this falls back \
                             to the plain file.";
        let palette = palette(window, cx);
        let form = self.filled(cx);
        let tabs = self.tabs(palette, window, cx);
        let body_hint = if form.is_saved {
            KEEPS
        } else {
            "the rule text"
        };
        let parts = Parts::default()
            .child(self.scope.clone())
            .child(tabs)
            .child(self.names.clone());
        let parts = match self.format {
            RuleFormat::General => {
                let files = "CLAUDE.md / GEMINI.md / AGENTS.md";
                parts.child(named("Providers", files, self.agents.clone(), palette))
            }
            RuleFormat::Copilot => {
                let about = show_field(&self.about, false, None, palette, cx);
                let globs = show_field(&self.globs, true, None, palette, cx);
                let loose = form.has_loose_globs();
                let loose = loose.then(|| remark(LOOSE, palette.dim()));
                let to = "optional · written to the rule file";
                let of = "optional · path-specific rule";
                let about = named("Description", to, about, palette);
                let globs = named("Applies to (globs)", of, globs, palette).children(loose);
                parts
                    .child(leading(about, self.about.focus_handle(cx)))
                    .child(leading(globs, self.globs.focus_handle(cx)))
            }
        };
        let body = named("Body", body_hint, self.body.clone(), palette);
        let parts = parts.child(leading(body, self.body.focus_handle(cx)));
        let focus = self.focus.clone();
        dialog(self, 600.0, &focus, parts, window, cx)
    }
}
