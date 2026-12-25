//! Where a routine works: a new session in a folder (`NewSessionConfig`), or one
//! of the user's (`SessionPicker`).

use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use fleetify_client::protocol::{Persona, Session};
use fleetify_viewmodel::agents::models::{self, AUTO};
use fleetify_viewmodel::routines::form::{folders, folders_found, sessions_found};
use fleetify_viewmodel::sessions::list::folder_name;
use gpui::{
    canvas, deferred, div, prelude::*, px, relative, AnyElement, Context, DismissEvent, Div,
    FontWeight, MouseButton, Role, SharedString, Stateful, Toggled, Window,
};
use gpui_base::input::Escape;

use super::{named, RoutineForm, BOXED};
use crate::assets::{mono, Icon};
use crate::library::files::{pick, What};
use crate::plugins::kit::{button, edge, surface, Boxed, Skin};
use crate::routines::kit::{fitting, search, Pill};
use crate::settings::parts::{filled, strong_line, Tone, Tones};
use crate::settings::providers::picker::{Hangs, ModelPicker, PicksModel as _};
use crate::theme::{cast, hsla, Palette};
use crate::ui::button::{faded, is_ringed, own_focus, own_ring, pressable};
use crate::ui::high;
use crate::ui::icon::icon;
use crate::ui::logo::logo;
use crate::ui::motion::Hover;
use crate::ui::text::{label, lettered};
use crate::ui::tooltip::titled;

const QUICK: Duration = Duration::from_millis(80);
/// What is around the settings of a new session.
const AROUND: f32 = 12.0;

impl RoutineForm {
    /// What a new session is made with.
    pub(super) fn new_session(
        &self,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let model = self.model_button(palette, window, cx);
        div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .p(px(AROUND))
            .rounded(px(8.0))
            .border_1()
            .border_color(edge(palette))
            .bg(surface(palette))
            .child(self.folder(palette, window, cx))
            .child(named("Model", false, model, palette))
            .child(div().flex().child(self.worktree(palette, window, cx)))
            .children(self.agents(palette, window, cx))
    }

    fn folder(&self, palette: Palette, window: &mut Window, cx: &mut Context<Self>) -> Div {
        const FIELD: Boxed = Boxed {
            size: 11.5,
            is_mono: true,
            ..BOXED
        };
        let suggested = self.suggestions(palette, window, cx);
        let field = FIELD.show(&self.folder, palette, window, cx);
        let field = div()
            .relative()
            .flex_1()
            .min_w_0()
            .when(suggested.is_some(), |field| {
                field.capture_action(cx.listener(|this, _: &Escape, _, cx| {
                    cx.stop_propagation();
                    this.suggests = false;
                    cx.notify();
                }))
            })
            .child(field)
            .children(suggested);
        let mark = icon(Icon::FolderOpen, 11.0).into_any_element();
        let browse = Pill::Outlined
            .button("Browse", Some(mark), palette, window, cx)
            .px(px(9.0))
            .on_click(cx.listener(|this, _, window, cx| this.browse(window, cx)));
        let row = div()
            .flex()
            .items_start()
            .gap(px(6.0))
            .child(field)
            .child(browse);
        named("Project folder", true, row, palette)
    }

    /// The folders that fit what is written, under the field.
    fn suggestions(
        &self,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement> {
        const SIZE: f32 = 11.0;
        const ROW: f32 = 1.5 * SIZE + 12.0;
        /// What is around the rows.
        const AROUND: f32 = 8.0;
        const MOST: f32 = 200.0;
        if !self.suggests {
            return None;
        }
        let known = folders(&super::sessions(self.state.read(cx)));
        let found = folders_found(&known, &self.folder.read(cx).value());
        if found.is_empty() {
            return None;
        }
        let height = (found.len() as f32 * ROW + AROUND).min(MOST);
        let rows = found.into_iter().enumerate().map(|(nth, path)| {
            let hover = Hover::of(("folder", nth), window, cx);
            let is_over = hover.is_on(cx);
            let color = if is_over {
                palette.high()
            } else {
                palette.low()
            };
            let shown = label(path.clone()).cut();
            div()
                .id(("folder", nth))
                .role(Role::MenuItem)
                .aria_label(path.clone())
                .flex_none()
                .py(px(6.0))
                .px(px(8.0))
                .rounded(px(5.0))
                .cursor_pointer()
                .text_color(color)
                .when(is_over, |row| row.bg(palette.srf()))
                .on_hover(hover.listen())
                .child(high(
                    1.5 * SIZE,
                    div().flex().min_w_0().child(shown),
                    palette,
                ))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, window, cx| {
                        // The field keeps the keyboard.
                        window.prevent_default();
                        cx.stop_propagation();
                        this.take_folder(&path, window, cx);
                    }),
                )
        });
        let rows: Vec<_> = rows.collect();
        let area = self.suggested.area("folders", window, cx);
        let area = area.p(px(3.0)).children(rows);
        let shadow = |shown, down, blur| {
            let color = gpui::black().opacity(shown);
            cast(color, [0.0, down], blur, 0.0)
        };
        let popover = lettered(div(), palette)
            .occlude()
            .absolute()
            .left_0()
            .right_0()
            .top(relative(1.0))
            .mt(px(4.0))
            .h(px(height))
            .rounded(px(7.0))
            .border_1()
            .border_color(strong_line(palette))
            .bg(hsla(palette.theme.color.surface.popover))
            .shadow(vec![shadow(0.35, 8.0, 24.0), shadow(0.18, 2.0, 8.0)])
            .font_family(mono(cx))
            .text_size(px(SIZE))
            .child(self.suggested.with_thumb("folders", area, palette));
        Some(deferred(popover))
    }

    fn take_folder(&mut self, path: &str, window: &mut Window, cx: &mut Context<Self>) {
        let path = path.to_owned();
        self.folder.update(cx, |field, cx| {
            let end = path.len();
            field.set_value(path, window, cx);
            field.set_selected_range(end..end, cx);
        });
        self.suggests = false;
        cx.notify();
    }

    /// Has the system's own window ask for the folder.
    fn browse(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.is_picking, true) {
            return;
        }
        let picked = pick(What::Folder, cx);
        cx.spawn_in(window, async move |this, cx| {
            let picked = picked.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.is_picking = false;
                match picked {
                    Ok(Some(folder)) => {
                        this.take_folder(&folder.display().to_string(), window, cx);
                    }
                    Ok(None) => {}
                    Err(why) => {
                        let overlays = this.state.read(cx).overlays.clone();
                        overlays.update(cx, |overlays, cx| {
                            overlays.tell("Couldn't pick a folder", why, window, cx);
                        });
                    }
                }
            });
        })
        .detach();
    }

    fn model_button(
        &self,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        const SIZE: f32 = 12.5;
        let chosen = self.chosen();
        let groups = self.state.read(cx).lineup().groups(&chosen.agent, &[]);
        let model = Some(&*chosen.model);
        let name = models::label(&groups, &chosen.agent, model);
        // One that isn't on the list any more may well have some.
        let is_listed = groups
            .iter()
            .any(|group| group.models.iter().any(|listed| Some(&*listed.id) == model));
        let has_effort = chosen.agent != AUTO
            && (!is_listed || !models::efforts(&groups, &chosen.agent, model).is_empty());
        let effort = has_effort.then(|| {
            let dot = div()
                .text_size(px(11.0))
                .text_color(palette.dim())
                .child(label("·"));
            let effort = div()
                .text_size(px(11.5))
                .text_color(palette.low())
                .child(label(models::effort_label(&chosen.effort).to_owned()));
            [dot.flex().flex_none(), effort.flex().flex_none()]
        });
        let is_open = self.picker.is_some();
        let tone = Tone {
            text: palette.high(),
            fill: palette.srf(),
            edge: if is_open {
                strong_line(palette)
            } else {
                edge(palette)
            },
        };
        let skin = Skin {
            tones: Tones::steady(tone),
            radius: 7.0,
            has_border: true,
            fades: Duration::ZERO,
        };
        let at = self.model_at.clone();
        let places = canvas(move |bounds, _, _| at.set(bounds), |_, (), _, _| ());
        let line = div()
            .flex()
            .items_center()
            .gap(px(7.0))
            .w_full()
            .text_size(px(SIZE))
            .child(logo(chosen.agent.clone(), 14.0))
            .child(div().flex().min_w_0().child(label(name.clone()).cut()))
            .children(effort.into_iter().flatten())
            .child(div().flex_1())
            .child(
                div()
                    .flex_none()
                    .text_color(palette.dim())
                    .child(icon(Icon::ChevronDown, 13.0)),
            );
        button("model", skin, true, window, cx)
            .aria_label(format!("Model: {name}"))
            .aria_expanded(is_open)
            .w_full()
            .py(px(8.0))
            .px(px(10.0))
            .child(places.absolute().inset(px(-1.0)))
            .child(high(1.5 * SIZE, line, palette).w_full())
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .on_click(cx.listener(|this, _, window, cx| this.turn_models(window, cx)))
    }

    /// Opens the panel of the models over the button, or closes it.
    fn turn_models(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(open) = &self.picker {
            open.update(cx, |_, cx| cx.emit(DismissEvent));
            return;
        }
        let state = self.state.read(cx);
        let (agents, overlays) = (state.agents.clone(), state.overlays.clone());
        state
            .runtime
            .spawn(async move { agents.discover("").await });
        let (state, of) = (self.state.clone(), cx.entity());
        let at = [Rc::clone(&self.model_at), Rc::clone(&self.model_at)];
        let chosen = self.chosen();
        let picker = cx.new(|cx| {
            let now = [&*chosen.agent, &*chosen.model];
            ModelPicker::new(state, (&of, Hangs::Over), at, now, window, cx)
        });
        cx.subscribe(&picker, |this, _, _: &DismissEvent, cx| {
            this.picker = None;
            cx.notify();
        })
        .detach();
        self.picker = Some(picker.clone());
        overlays.update(cx, |overlays, cx| overlays.open_menu(&picker, window, cx));
        cx.notify();
    }

    fn worktree(
        &self,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        const NAME: &str = "Run in a git worktree";
        const ABOUT: &str = "Isolates the routine's changes from your working tree.";
        let is_on = self.routine.use_worktree;
        let [fill, line] = if is_on {
            [palette.med(); 2]
        } else {
            [palette.med().opacity(0.0), palette.ghost()]
        };
        let fill = faded("worktree fill", fill, QUICK, window, cx);
        let line = faded("worktree edge", line, QUICK, window, cx);
        let tick = is_on.then(|| {
            div()
                .text_color(hsla(palette.theme.color.surface.card))
                .child(icon(Icon::Check, 9.0).stroke(3.0))
        });
        let mark = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .mt(px(1.0))
            .size(px(14.0))
            .rounded(px(3.0))
            .border_1()
            .border_color(line)
            .bg(fill)
            .children(tick);
        let said = |text: &'static str, size: f32, color| {
            let text = div()
                .flex()
                .text_size(px(size))
                .text_color(color)
                .child(label(text));
            high(1.35 * size, text, palette)
        };
        let texts = div()
            .flex()
            .flex_col()
            .gap(px(1.0))
            .child(said(NAME, 12.0, palette.high()))
            .child(said(ABOUT, 10.5, palette.dim()));
        let skin = Skin::still(palette.high(), None, None, 3.0);
        button("worktree", skin, true, window, cx)
            .role(Role::CheckBox)
            .aria_label(NAME)
            .aria_toggled(if is_on { Toggled::True } else { Toggled::False })
            .items_start()
            .gap(px(8.0))
            .child(mark)
            .child(texts)
            .on_click(cx.listener(|this, _, _, cx| {
                this.routine.use_worktree = !this.routine.use_worktree;
                cx.notify();
            }))
    }

    /// The ready-made agents, where there are some.
    fn agents(&self, palette: Palette, window: &mut Window, cx: &mut Context<Self>) -> Option<Div> {
        const NAME: &str = "Quick agent template";
        const GAP: f32 = 6.0;
        if self.personas.is_empty() || !self.state.read(cx).lineup().features.personas {
            return None;
        }
        let picked = self.routine.agent_template.clone();
        let of_picked = picked.as_ref().map(|id| {
            let persona = self.personas.iter().find(|persona| persona.id == *id);
            let name = persona.map_or(id, |persona| &persona.name);
            div()
                .flex()
                .text_color(palette.high())
                .child(label(format!("· {name}")))
        });
        let skin = Skin::still(palette.low(), None, None, 2.0);
        let head = div()
            .flex()
            .items_center()
            .gap(px(5.0))
            .text_size(px(11.0))
            .child(icon(Icon::ChevronDown, 10.0))
            .child(label(NAME))
            .children(of_picked);
        let head = button("agents", skin, true, window, cx)
            .aria_label(NAME)
            .aria_expanded(self.shows_personas)
            .py(px(3.0))
            .child(high(16.5, head, palette))
            .on_click(cx.listener(|this, _, _, cx| {
                this.shows_personas = !this.shows_personas;
                cx.notify();
            }));
        let all = self.shows_personas.then(|| {
            let all = self.personas.iter();
            let all = all.map(|persona| self.agent(persona, palette, window, cx));
            let all: Vec<_> = all.collect();
            let columns = fitting(self.room - 2.0 * (AROUND + 1.0), 160.0, GAP);
            div()
                .grid()
                .grid_cols(columns)
                .gap(px(GAP))
                .mt(px(8.0))
                .children(all)
        });
        Some(
            div()
                .mt(px(2.0))
                .child(div().flex().child(head))
                .children(all),
        )
    }

    fn agent(
        &self,
        persona: &Persona,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let is_on = self.routine.agent_template.as_ref() == Some(&persona.id);
        let tone = |fill| Tone {
            text: palette.high(),
            fill,
            edge: if is_on {
                strong_line(palette)
            } else {
                edge(palette)
            },
        };
        let skin = Skin {
            tones: Tones {
                rest: tone(if is_on {
                    filled(palette)
                } else {
                    palette.srf()
                }),
                hovered: tone(filled(palette)),
            },
            radius: 7.0,
            has_border: true,
            fades: QUICK,
        };
        let line = |text: &str, size: f32, color| {
            let text = div()
                .flex()
                .min_w_0()
                .text_size(px(size))
                .text_color(color)
                .child(label(text.to_owned()).cut());
            high(1.5 * size, text, palette)
        };
        let texts = div()
            .flex_1()
            .min_w_0()
            .child(line(&persona.name, 11.5, palette.high()).font_weight(FontWeight::MEDIUM))
            .child(line(&persona.brief, 10.0, palette.dim()));
        let mark = div()
            .flex()
            .flex_none()
            .text_size(px(13.0))
            .line_height(relative(1.0))
            .child(label(persona.icon.clone()));
        let id = persona.id.clone();
        let button = button(persona.id.clone(), skin, true, window, cx)
            .aria_label(persona.name.clone())
            .aria_selected(is_on)
            .min_w_0()
            .gap(px(7.0))
            .py(px(7.0))
            .px(px(9.0))
            .child(mark)
            .child(texts)
            .children(is_on.then(|| icon(Icon::Check, 10.0)))
            .on_click(cx.listener(move |this, _, _, cx| {
                let picked = &mut this.routine.agent_template;
                let is_it = picked.as_ref() == Some(&id);
                *picked = (!is_it).then(|| id.clone());
                cx.notify();
            }));
        titled(button, persona.brief.clone())
    }

    /// The sessions to work in.
    pub(super) fn session_list(
        &self,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        const ROW: f32 = 25.0;
        const MOST: f32 = 240.0;
        let all = super::sessions(self.state.read(cx));
        if all.is_empty() {
            return none(palette);
        }
        let query = self.query.read(cx).value();
        let found = sessions_found(&all, &query);
        let content = if found.is_empty() {
            let none = div()
                .flex()
                .justify_center()
                .text_size(px(11.0))
                .text_color(palette.ghost())
                .child(label("No matches."));
            high(16.5, none, palette).my(px(16.0)).into_any_element()
        } else {
            let height = (found.len() as f32 * ROW + 4.0).min(MOST);
            let rows = found.iter();
            let rows = rows.map(|session| self.session(session, palette, window, cx));
            let rows: Vec<_> = rows.collect();
            let area = self.sessions.area("sessions", window, cx);
            let area = area.py(px(2.0)).children(rows);
            div()
                .h(px(height))
                .child(self.sessions.with_thumb("sessions", area, palette))
                .into_any_element()
        };
        div()
            .child(search(&self.query, palette, window, cx).mb(px(4.0)))
            .child(content)
    }

    fn session(
        &self,
        session: &Arc<Session>,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        const RADIUS: f32 = 5.0;
        let is_on = self.routine.resume_session_id.as_ref() == Some(&session.id);
        let name = SharedString::from(&session.title);
        let folder = match folder_name(&session.project_path) {
            "" => &session.project_path,
            name => name,
        };
        let folder = div()
            .flex()
            .flex_none()
            .max_w(px(180.0))
            .font_family(mono(cx))
            .text_size(px(10.5))
            .line_height(relative(1.0))
            .text_color(palette.ghost())
            .child(label(folder.to_owned()).cut());
        let id = SharedString::from(&session.id);
        let row = window.with_id(id.clone(), |window| {
            let hover = Hover::of("hover", window, cx);
            let fill = match (is_on, hover.is_on(cx)) {
                (true, _) => filled(palette),
                (false, true) => palette.srf(),
                (false, false) => palette.srf().opacity(0.0),
            };
            let fill = faded("fill", fill, QUICK, window, cx);
            let focus = own_focus("focus", window, cx);
            let (weight, color) = if is_on {
                (FontWeight::MEDIUM, palette.high())
            } else {
                (FontWeight::NORMAL, palette.med())
            };
            let title = div()
                .flex()
                .flex_1()
                .min_w_0()
                .text_size(px(12.5))
                .line_height(px(17.0))
                .font_weight(weight)
                .text_color(color)
                .child(label(name.clone()).cut());
            let tick = is_on.then(|| {
                div()
                    .flex_none()
                    .ml(px(4.0))
                    .text_color(palette.low())
                    .child(icon(Icon::Check, 10.0))
            });
            let picked = session.id.clone();
            pressable("session", name)
                .role(Role::RadioButton)
                .aria_selected(is_on)
                .track_focus(&focus)
                .relative()
                .w_full()
                .flex_none()
                .gap(px(8.0))
                .py(px(4.0))
                .px(px(9.0))
                .rounded(px(RADIUS))
                .bg(fill)
                .on_hover(hover.listen())
                .children(self.sessions.follow(&focus, None, window, cx))
                .children(own_ring(is_ringed(&focus, window, cx), RADIUS, 0.0))
                .child(logo(session.tool.clone(), 11.0))
                .child(title)
                .child(folder)
                .children(tick)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.routine.resume_session_id = Some(picked.clone());
                    cx.notify();
                }))
        });
        div().id(id).child(row).into_any_element()
    }
}

/// What shows while there is no session.
fn none(palette: Palette) -> Div {
    let line = |text: &'static str, size: f32, color| {
        let text = div()
            .flex()
            .justify_center()
            .text_size(px(size))
            .text_color(color)
            .child(label(text));
        high(1.5 * size, text, palette)
    };
    div()
        .py(px(18.0))
        .px(px(14.0))
        .rounded(px(8.0))
        .border_1()
        .border_color(edge(palette))
        .bg(surface(palette))
        .child(line("No sessions to resume.", 11.5, palette.low()).mb(px(3.0)))
        .child(line(
            "Create one from the sidebar first, then come back.",
            10.5,
            palette.ghost(),
        ))
}
