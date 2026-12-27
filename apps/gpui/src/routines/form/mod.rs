//! The form that makes a routine or changes one (`NewRoutineForm`).

mod instructions;
mod modes;
mod place;
mod time;

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use fleetify_client::protocol::{Persona, Session};
use fleetify_viewmodel::agents::models::AUTO;
use fleetify_viewmodel::routines::form::sessions_of_user;
use fleetify_viewmodel::routines::{Routine, Schedule, Target};
use gpui::{
    div, prelude::*, px, relative, Bounds, Context, Div, Entity, EventEmitter, Pixels, Task, Window,
};
use gpui_base::input::{InputEvent, InputState};

use self::instructions::Enhanced;
use self::modes::ModeMenu;
use self::time::{Picked, TimeField};
use super::kit::{back, capitals, choices, over_page, Choice, Pill};
use crate::plugins::kit::{edge, surface, Boxed};
use crate::settings::parts::RED;
use crate::settings::providers::picker::{Chosen, ModelPicker, PicksModel};
use crate::state::AppState;
use crate::theme::{palette, Palette};
use crate::ui::body::{BodyField, Written};
use crate::ui::field::field;
use crate::ui::high;
use crate::ui::icon::icon;
use crate::ui::scroll::SmoothScroll;
use crate::ui::text::{label, paragraph};

const EFFORT: &str = "high";

/// How the user leaves the form.
pub enum Done {
    Saved(Box<Routine>),
    /// The routine that was to be changed. Empty for a new one.
    Left(String),
}

pub struct RoutineForm {
    state: Entity<AppState>,
    /// What is in the form, but for the texts of its fields.
    routine: Routine,
    /// What it was called.
    was: String,
    personas: Vec<Persona>,
    shows_personas: bool,
    name: Entity<InputState>,
    about: Entity<InputState>,
    instructions: Entity<BodyField>,
    enhanced: Enhanced,
    /// Takes away again what is said of the enhancing.
    forgets_enhanced: Task<()>,
    /// Where the button of the modes is, and their menu.
    mode_at: Rc<Cell<Bounds<Pixels>>>,
    modes: Option<Entity<ModeMenu>>,
    folder: Entity<InputState>,
    /// Whether folders are suggested under the field.
    suggests: bool,
    suggested: SmoothScroll,
    /// Whether the system's window is open.
    is_picking: bool,
    /// Where the button of the models is, and their panel.
    model_at: Rc<Cell<Bounds<Pixels>>>,
    picker: Option<Entity<ModelPicker<Self>>>,
    /// What the sessions are searched for.
    query: Entity<InputState>,
    sessions: SmoothScroll,
    time: Entity<TimeField>,
    /// How wide it is.
    pub room: f32,
}

impl EventEmitter<Done> for RoutineForm {}

/// A field that is `follow`ed: the form is drawn again as something is written.
fn text_field(
    hint: &'static str,
    text: &str,
    window: &mut Window,
    cx: &mut Context<RoutineForm>,
) -> Entity<InputState> {
    let field = field(hint, window, cx);
    let text = text.to_owned();
    field.update(cx, |field, cx| field.set_value(text, window, cx));
    cx.subscribe(&field, |_, _, event, cx| {
        if matches!(event, InputEvent::Change) {
            cx.notify();
        }
    })
    .detach();
    field
}

impl RoutineForm {
    pub fn new(
        state: Entity<AppState>,
        mut routine: Routine,
        personas: Vec<Persona>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&state, |_, _, cx| cx.notify()).detach();
        if routine.id.is_empty() {
            let shared = state.read(cx);
            let sessions = sessions(shared);
            if let Some(last) = sessions.first().filter(|_| routine.project_path.is_empty()) {
                routine.project_path.clone_from(&last.project_path);
            }
            routine.use_known_agent(shared.lineup());
        }
        let [name, about] = [
            ("daily-briefing", &routine.name),
            (
                "One-line description of what this routine does",
                &routine.description,
            ),
        ]
        .map(|(hint, text)| text_field(hint, text, window, cx));
        let folder = text_field(
            "/Users/you/projects/myapp",
            &routine.project_path,
            window,
            cx,
        );
        cx.subscribe(&folder, |this, _, event, cx| {
            this.suggests = match event {
                InputEvent::Focus | InputEvent::Change => true,
                InputEvent::Blur => false,
                InputEvent::PressEnter { .. } => return,
            };
            cx.notify();
        })
        .detach();
        let query = text_field("Search sessions…", "", window, cx);
        let instructions = cx.new(|cx| BodyField::new(instructions::LOOK, window, cx));
        let text = routine.instructions.clone();
        instructions.update(cx, |field, cx| field.write(text, window, cx));
        cx.subscribe(&instructions, |_, _, _: &Written, cx| cx.notify())
            .detach();
        let at = routine.schedule_time.clone();
        let time = cx.new(|cx| TimeField::new(&at, cx));
        cx.subscribe(&time, |this, _, picked: &Picked, _| {
            this.routine.schedule_time.clone_from(&picked.0);
        })
        .detach();
        Self {
            state,
            was: routine.name.clone(),
            routine,
            personas,
            shows_personas: false,
            name,
            about,
            instructions,
            enhanced: Enhanced::No,
            forgets_enhanced: Task::ready(()),
            mode_at: Rc::default(),
            modes: None,
            folder,
            suggests: false,
            suggested: SmoothScroll::default(),
            is_picking: false,
            model_at: Rc::default(),
            picker: None,
            query,
            sessions: SmoothScroll::default(),
            time,
            room: 0.0,
        }
    }

    /// The routine with what is in the fields.
    fn filled_in(&self, cx: &Context<Self>) -> Routine {
        let text = |field: &Entity<InputState>| field.read(cx).value().to_string();
        Routine {
            name: text(&self.name),
            description: text(&self.about),
            instructions: self.instructions.read(cx).text(cx),
            project_path: text(&self.folder),
            ..self.routine.clone()
        }
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        let routine = self.filled_in(cx);
        if routine.is_complete() {
            cx.emit(Done::Saved(Box::new(routine.tidied())));
        }
    }

    fn leave(&mut self, cx: &mut Context<Self>) {
        cx.emit(Done::Left(self.routine.id.clone()));
    }

    fn head(&self, palette: Palette) -> Div {
        const NEW: &str = "Anything an agent can do — code review, email triage, briefings, \
                           daily digests — packaged into a task that runs on its own.";
        const CHANGED: &str =
            "Changes apply to the next scheduled run. The run history stays attached.";
        let (title, about) = if self.routine.id.is_empty() {
            ("New routine".to_owned(), NEW)
        } else {
            (format!("Edit {}", self.was), CHANGED)
        };
        let title = div()
            .flex()
            .min_w_0()
            .text_size(px(18.0))
            .line_height(relative(1.1))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .text_color(palette.high())
            .child(label(title).spacing(-0.01).cut());
        let about = div()
            .mt(px(4.0))
            .text_size(px(12.0))
            .line_height(relative(1.45))
            .text_color(palette.dim())
            .child(paragraph(about).in_room_of(self.room));
        div()
            .mb(px(16.0))
            .child(high(19.8, title, palette))
            .child(about)
    }

    fn identity(&self, palette: Palette, window: &mut Window, cx: &mut Context<Self>) -> Div {
        const GAP: f32 = 8.0;
        let name = BOXED.show(&self.name, palette, window, cx);
        let about = BOXED.show(&self.about, palette, window, cx);
        let of_name = (self.room - GAP) / 2.4;
        let name = named("Name", true, name, palette);
        let about = named("Description", true, about, palette);
        div()
            .flex()
            .gap(px(GAP))
            .mb(px(18.0))
            .child(name.flex_none().w(px(of_name)))
            .child(about.flex_1().min_w_0())
    }

    fn schedule(&self, palette: Palette, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let now = self.routine.schedule;
        let all = Schedule::ALL.map(|schedule| Choice {
            name: schedule.label(),
            is_on: schedule == now,
            count: None,
        });
        let pick = |this: &mut Self, nth: usize, cx: &mut Context<Self>| {
            this.routine.schedule = Schedule::ALL[nth];
            cx.notify();
        };
        let picks = window.with_id("schedule", |window| {
            choices(all, [4.0, 10.0], palette, window, cx, pick)
        });
        let time = now.has_time().then(|| {
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .mt(px(10.0))
                .text_size(px(12.0))
                .text_color(palette.low())
                .child(label("At"))
                .child(self.time.clone())
        });
        let awake = (now != Schedule::Manual).then(|| awake(self.room, palette));
        div()
            .mb(px(22.0))
            .child(div().id("schedule").child(picks))
            .children(time)
            .children(awake)
    }

    fn foot(&self, palette: Palette, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let is_complete = self.filled_in(cx).is_complete();
        let cancel = Pill::Outlined
            .button("Cancel", None, palette, window, cx)
            .on_click(cx.listener(|this, _, _, cx| this.leave(cx)));
        let name = if self.routine.id.is_empty() {
            "Create"
        } else {
            "Save changes"
        };
        let save = Pill::Filled
            .offered(name, is_complete, palette, window, cx)
            .on_click(cx.listener(|this, _, _, cx| this.save(cx)));
        div()
            .flex()
            .justify_end()
            .gap(px(8.0))
            .mt(px(8.0))
            .child(cancel)
            .child(save)
    }
}

/// The sessions a routine can work in.
fn sessions(state: &AppState) -> Vec<Arc<Session>> {
    let all: Vec<_> = state.sessions().cloned().collect();
    sessions_of_user(&all, state.list().fleet.as_deref())
}

const BOXED: Boxed = Boxed {
    y: 7.0,
    x: 10.0,
    radius: 7.0,
    size: 12.0,
    is_mono: false,
    is_lit: false,
};

/// The name of a part of the form.
fn section(name: &str, palette: Palette) -> Div {
    let name = capitals(name, 10.5, palette.ghost());
    high(15.75, name, palette).mb(px(8.0))
}

/// Something to fill in, with what it is over it.
fn named(name: &str, is_required: bool, field: impl IntoElement, palette: Palette) -> Div {
    let star = is_required.then(|| {
        div()
            .flex()
            .ml(px(4.0))
            .text_color(gpui::rgb(RED))
            .child(label("*"))
    });
    let name = div()
        .flex()
        .text_size(px(11.0))
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(palette.low())
        .child(label(name.to_owned()))
        .children(star);
    div()
        .child(high(16.5, name, palette).mb(px(5.0)))
        .child(field)
}

/// That routines run only while the app does, over `room`.
fn awake(room: f32, palette: Palette) -> Div {
    const SAYS: &str = "Local routines only run while Fleet is open. For always-on schedules, \
                        enable launch on login.";
    /// What is beside the words.
    const BESIDE: f32 = 45.0;
    let mark = div()
        .flex_none()
        .mt(px(1.0))
        .text_color(palette.dim())
        .child(icon(crate::assets::Icon::Info, 12.0));
    div()
        .flex()
        .items_start()
        .gap(px(9.0))
        .mt(px(12.0))
        .py(px(8.0))
        .px(px(11.0))
        .rounded(px(7.0))
        .border_1()
        .border_color(edge(palette))
        .bg(surface(palette))
        .text_size(px(11.5))
        .line_height(relative(1.45))
        .text_color(palette.low())
        .child(mark)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(paragraph(SAYS).in_room_of(room - BESIDE)),
        )
}

impl PicksModel for RoutineForm {
    fn chosen(&self) -> Chosen {
        let effort = self.routine.effort.as_deref().unwrap_or(EFFORT);
        Chosen {
            agent: self.routine.provider.clone(),
            model: self.routine.model_id.clone(),
            effort: effort.to_owned(),
        }
    }

    fn pick(&mut self, agent: String, model: String, cx: &mut Context<Self>) {
        let state = self.state.read(cx);
        let model = if agent == AUTO { AUTO } else { &model };
        self.routine.use_model(&agent, model, state.lineup());
        cx.notify();
    }

    fn pick_effort(&mut self, effort: String, cx: &mut Context<Self>) {
        self.routine.effort = Some(effort);
        cx.notify();
    }
}

impl Render for RoutineForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let target = self.routine.target;
        let back = back("Back to Routines", palette, window, cx)
            .on_click(cx.listener(|this, _, _, cx| this.leave(cx)));
        let targets = [
            (Target::New, "New session each run"),
            (Target::Resume, "Resume existing session"),
        ]
        .map(|(of, name)| Choice {
            name,
            is_on: of == target,
            count: None,
        });
        let pick = |this: &mut Self, nth: usize, cx: &mut Context<Self>| {
            this.routine.target = [Target::New, Target::Resume][nth];
            cx.notify();
        };
        let targets = window.with_id("target", |window| {
            choices(targets, [5.0, 12.0], palette, window, cx, pick)
        });
        let works_in = match target {
            Target::New => self.new_session(palette, window, cx),
            Target::Resume => self.session_list(palette, window, cx),
        };
        div()
            .child(over_page(back))
            .child(self.head(palette))
            .child(section("Identity", palette))
            .child(self.identity(palette, window, cx))
            .child(section("Instructions", palette))
            .child(self.told(palette, window, cx))
            .child(section("Target", palette))
            .child(div().id("target").child(targets))
            .child(works_in.mt(px(12.0)).mb(px(22.0)))
            .child(section("Schedule", palette))
            .child(self.schedule(palette, window, cx))
            .child(self.foot(palette, window, cx))
    }
}
