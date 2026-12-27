//! Writing a hook, and changing one (`library/hook-form.tsx`).

use fleetify_client::protocol::{HandlerFile, HookMode, LibraryDraft, LibraryItem, LibraryKind};
use fleetify_viewmodel::library::{agents_for, command_for, HookForm, GATEWAY_EVENTS};
use gpui::{
    div, prelude::*, px, App, Context, DismissEvent, Div, Entity, EventEmitter, FocusHandle,
    Focusable, FontWeight, SharedString, Toggled, Window,
};
use gpui_base::input::InputState;

use super::agents::AgentSelect;
use super::files::pick_file;
use super::kit::{
    dialog, leading, limit, named, picker, remark, segment, segments, show_field, text_field,
    Editor, Parts, Saver,
};
use super::names::NameFields;
use super::scope::ScopeBar;
use super::store::LibraryStore;
use crate::assets::{mono, Icon};
use crate::settings::parts::{line, strong_line};
use crate::settings::select::{Select, Shape};
use crate::settings::tools::press;
use crate::state::AppState;
use crate::theme::{palette, Palette};
use crate::ui::icon::icon;
use crate::ui::text::label;

/// The list of what a hook can run at.
const TRIGGERS: Shape = Shape {
    y: 7.0,
    before: 14.0,
    after: 24.0,
    radius: 7.0,
    size: 13.0,
    arrow: 1.0,
    mark: 13.0,
    is_mono: false,
    is_flat: false,
    is_wide: true,
};

pub struct HookDialog {
    state: Entity<AppState>,
    /// As it was at first.
    first: HookForm,
    agents: Entity<AgentSelect>,
    names: Entity<NameFields>,
    scope: Entity<ScopeBar>,
    /// What it runs at. The list only shows those of the picked agent.
    trigger: String,
    triggers: Entity<Select>,
    matcher: Entity<InputState>,
    command: Entity<InputState>,
    timeout: Entity<InputState>,
    events: Vec<String>,
    handler: Option<HandlerFile>,
    about: Entity<InputState>,
    /// Whether the system's window is open.
    is_picking: bool,
    saver: Saver,
    focus: FocusHandle,
}

impl EventEmitter<DismissEvent> for HookDialog {}

impl Focusable for HookDialog {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.names.focus_handle(cx)
    }
}

impl Editor for HookDialog {
    fn kind(&self) -> &'static str {
        "Hook"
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

/// What the agent of `form` lets a hook run at, after what says to pick one.
fn options(form: &HookForm) -> Vec<(String, SharedString)> {
    let hint = (String::new(), "Select a trigger…".into());
    let triggers = form.triggers();
    let triggers = triggers.map(|(trigger, name)| (trigger.id.to_owned(), name.into()));
    [hint].into_iter().chain(triggers).collect()
}

/// The digits of what is typed for a number of seconds.
fn seconds(typed: &str) -> String {
    const MOST: usize = 9;
    let digits = typed.chars().filter(char::is_ascii_digit);
    digits.take(MOST).collect()
}

impl HookDialog {
    /// For a new one, or to change `item`.
    pub fn new(
        state: Entity<AppState>,
        store: Entity<LibraryStore>,
        item: Option<&LibraryItem>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let first = item.map(HookForm::of).unwrap_or_default();
        let offered = agents_for(LibraryKind::Hook);
        let picked = first.agent.iter().cloned().collect();
        let agents = cx.new(|_| AgentSelect::new(state.clone(), offered, picked).single());
        let names = cx
            .new(|cx| NameFields::new("My hook".into(), &first.names, first.is_saved, window, cx));
        let scope =
            cx.new(|_| ScopeBar::new(state.clone(), first.scope, first.folder.clone(), None));
        let overlays = state.read(cx).overlays.clone();
        let triggers = cx.new(|_| {
            Select::new(overlays, "Trigger", TRIGGERS, options(&first))
                .hinted()
                .plain()
                .picked(&first.trigger)
        });
        cx.observe(&agents, |this, _, cx| this.offer(cx)).detach();
        cx.observe(&names, |_, _, cx| cx.notify()).detach();
        cx.observe(&scope, |_, _, cx| cx.notify()).detach();
        cx.observe(&triggers, |this, triggers, cx| {
            let picked = triggers.read(cx).value().unwrap_or_default();
            // None shows as picked while the agent doesn't have it.
            if !picked.is_empty() {
                this.trigger = picked.to_owned();
            }
            cx.notify();
        })
        .detach();
        let mut filled = |hint, text: &str| text_field(hint, text, window, cx);
        let matcher = filled("Bash", &first.matcher);
        let command = filled("npx prettier --write ${file}", &first.command);
        let timeout = filled("30", &first.timeout);
        let about = filled("", &first.about);
        limit(&timeout, seconds, window, cx);
        Self {
            state,
            agents,
            names,
            scope,
            trigger: first.trigger.clone(),
            triggers,
            matcher,
            command,
            timeout,
            events: first.events.clone(),
            handler: None,
            about,
            first,
            is_picking: false,
            saver: Saver::new(store, item.map(|item| item.id.clone())),
            focus: cx.focus_handle(),
        }
    }

    /// The form as it is filled in now.
    fn filled(&self, cx: &App) -> HookForm {
        let text = |field: &Entity<InputState>| field.read(cx).value().to_string();
        let scope = self.scope.read(cx);
        HookForm {
            is_saved: self.first.is_saved,
            agent: self.agents.read(cx).picked().first().cloned(),
            names: self.names.read(cx).names(cx),
            scope: scope.scope,
            folder: scope.folder.clone(),
            trigger: self.trigger.clone(),
            matcher: text(&self.matcher),
            command: text(&self.command),
            timeout: text(&self.timeout),
            events: self.events.clone(),
            handler: self.handler.clone(),
            saved_file: self.first.saved_file.clone(),
            about: text(&self.about),
        }
    }

    /// Offers what the agent has that is picked now.
    fn offer(&mut self, cx: &mut Context<Self>) {
        let options = options(&self.filled(cx));
        self.triggers.update(cx, |triggers, cx| {
            triggers.offer(options, cx);
            triggers.show(&self.trigger, cx);
        });
        cx.notify();
    }

    fn pick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
                        let form = this.filled(cx);
                        if form.mode() == HookMode::Command && form.command.trim().is_empty() {
                            let command = command_for(&file.name);
                            this.command.update(cx, |field, cx| {
                                field.set_value(command, window, cx);
                            });
                        }
                        this.handler = Some(file.into_handler());
                    }
                    Ok(None) => {}
                    Err(why) => this.state.read(cx).overlays.clone().update(cx, |all, cx| {
                        all.tell("Couldn't read the file", why, window, cx);
                    }),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The file that the hook runs, or a button to pick one.
    fn handler(
        &self,
        form: &HookForm,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let words = if self.handler.is_some() {
            "Replace file"
        } else {
            "Choose file…"
        };
        let pick = picker("Choose file", palette, window, cx)
            .aria_label(words)
            .child(icon(Icon::Upload, 13.0))
            .child(label(words))
            .on_click(cx.listener(|this, _, window, cx| this.pick(window, cx)));
        let picked = self.handler.as_ref().map(|file| {
            let remove = press("Remove", [2.0, 0.0], true, window, cx)
                .ml(px(6.0))
                .text_color(palette.dim())
                .child(label("×"))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.handler = None;
                    cx.notify();
                }));
            div()
                .flex()
                .min_w_0()
                .items_center()
                .text_size(px(12.0))
                .text_color(palette.high())
                .child(
                    div()
                        .flex()
                        .min_w_0()
                        .font_family(mono(cx))
                        .child(label(file.name.clone()).cut()),
                )
                .child(remove)
        });
        let saved = form.saved_file.as_ref().filter(|_| form.lacks_file());
        let missing = saved.map(|name| format!("Choose “{name}” again to save this hook."));
        div()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(pick)
                    .children(picked),
            )
            .children(missing.map(|why| remark(why, palette.dim())))
    }

    /// What is asked of a hook that runs a command.
    fn command(
        &self,
        parts: Parts,
        form: &HookForm,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Parts {
        const NONE: &str = "This provider has no configurable command triggers.";
        const NO_FILE: &str = "Choose a handler file for ${file} to save this hook.";
        let trigger = if form.triggers().next().is_none() {
            div()
                .flex()
                .text_size(px(12.0))
                .text_color(palette.dim())
                .child(label(NONE))
                .into_any_element()
        } else {
            self.triggers.clone().into_any_element()
        };
        let takes_tools = form.picked().is_some_and(|trigger| trigger.is_for_tools);
        let matcher = takes_tools.then(|| {
            let hint = "optional · tool-name regex (e.g. Bash, Edit|Write)";
            let matcher = show_field(&self.matcher, true, None, palette, cx);
            let matcher = named("Matcher", hint, matcher, palette);
            leading(matcher, self.matcher.focus_handle(cx))
        });
        let file_hint = "optional · copied into the hooks dir; sets ${file}";
        let file = self.handler(form, palette, window, cx);
        let command = show_field(&self.command, true, None, palette, cx);
        let command_hint = "${file} = the copied handler's path";
        let lacks_file = form.lacks_file() && form.saved_file.is_none();
        let lacks_file = lacks_file.then(|| remark(NO_FILE, palette.dim()));
        let command = named("Command", command_hint, command, palette).children(lacks_file);
        let timeout = show_field(&self.timeout, false, None, palette, cx);
        let timeout = named("Timeout", "optional · seconds", timeout, palette);
        parts
            .child(named(
                "Trigger",
                "the provider's native event",
                trigger,
                palette,
            ))
            .children(matcher)
            .child(named("Handler file", file_hint, file, palette))
            .child(leading(command, self.command.focus_handle(cx)))
            .child(leading(timeout, self.timeout.focus_handle(cx)))
    }

    /// What Hermes's gateway can call a hook at.
    fn events(&self, palette: Palette, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let events = GATEWAY_EVENTS.map(|event| {
            let is_on = self.events.iter().any(|on| on == event);
            let chip = press(event, [7.0, 1.0], true, window, cx)
                .aria_toggled(if is_on { Toggled::True } else { Toggled::False })
                .py(px(5.0))
                .px(px(11.0))
                .border_1()
                .font_family(mono(cx))
                .text_size(px(12.0));
            let chip = if is_on {
                chip.border_color(strong_line(palette))
                    .bg(palette.srf())
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(palette.high())
            } else {
                chip.border_color(line(palette))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(palette.med())
            };
            chip.child(label(event))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if is_on {
                        this.events.retain(|on| on != event);
                    } else {
                        this.events.push(event.to_owned());
                    }
                    cx.notify();
                }))
        });
        div().flex().flex_wrap().gap(px(6.0)).children(events)
    }
}

impl Render for HookDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        const AGENT: &str = "which agent this hook targets — triggers are that provider's native \
                             events";
        const PLUGIN: &str = "required · an OpenCode 2 plugin (.ts), copied to \
                              ~/.config/opencode/plugin/";
        const HANDLER: &str = "required · handler.py copied to ~/.hermes/hooks/<slug>/";
        const EVENTS: &str = "required · gateway events the handler subscribes to";
        let palette = palette(window, cx);
        let form = self.filled(cx);
        let kinds = form.is_for_hermes().then(|| {
            let kinds = [
                segment("Gateway (handler.py)", true, true, palette, window, cx),
                segment("Shell — n/a v1", false, false, palette, window, cx),
            ];
            // As wide as the form, as today.
            named("Hermes hook type", "", segments(kinds, palette), palette)
        });
        let parts = Parts::default()
            .child(named("Provider", AGENT, self.agents.clone(), palette))
            .children(kinds)
            .child(self.names.clone())
            .child(named("Scope", "", self.scope.clone(), palette));
        let parts = match form.mode() {
            HookMode::Command => self.command(parts, &form, palette, window, cx),
            HookMode::Plugin => {
                let file = self.handler(&form, palette, window, cx);
                parts.child(named("Plugin file", PLUGIN, file, palette))
            }
            HookMode::Gateway => {
                let events = self.events(palette, window, cx);
                let file = self.handler(&form, palette, window, cx);
                parts
                    .child(named("Events", EVENTS, events, palette))
                    .child(named("Handler", HANDLER, file, palette))
            }
        };
        let about = show_field(&self.about, false, None, palette, cx);
        let about = named("Description", "optional", about, palette);
        let parts = parts.child(leading(about, self.about.focus_handle(cx)));
        let focus = self.focus.clone();
        dialog(self, 600.0, &focus, parts, window, cx)
    }
}
