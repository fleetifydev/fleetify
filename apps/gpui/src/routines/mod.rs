//! The routines (`workflows/WorkflowsPage.tsx`): tasks that agents do again and
//! again, what became of them, and the form that makes one.

mod card;
mod detail;
mod form;
mod kit;
mod list;
mod menus;
mod run;
mod runs;
mod templates;

use std::time::Duration;

use fleetify_client::protocol::{AgentTemplate, Persona};
use fleetify_client::ClientError;
use fleetify_host::routines::Routines;
use fleetify_viewmodel::routines::Routine;
use gpui::{div, prelude::*, px, Context, Entity, SharedString, Subscription, Task, Window};
use gpui_base::input::{InputEvent, InputState};

use self::form::{Done, RoutineForm};
use self::kit::Scene;
use self::list::Tab;
use self::menus::RowMenu;
use self::run::RunView;
use crate::ask::ask;
use crate::overlays::Overlays;
use crate::settings::providers::kit::redrawn_by;
use crate::state::AppState;
use crate::theme::palette;
use crate::ui::dialog::Question;
use crate::ui::field::field;
use crate::ui::page::{coming, page, Column};
use crate::ui::scroll::SmoothScroll;
use crate::ui::text::label;

/// How often what the page says of times is said again.
const TELLS_TIME: Duration = Duration::from_secs(30);

/// What the page shows.
enum View {
    List,
    Form {
        form: Entity<RoutineForm>,
        _done: Subscription,
    },
    Routine(String),
    Run {
        routine: String,
        view: Entity<RunView>,
    },
}

pub struct RoutinesPage {
    state: Entity<AppState>,
    routines: Routines,
    view: View,
    tab: Tab,
    query: Entity<InputState>,
    is_searching: bool,
    /// The agents to start a routine from.
    templates: Vec<AgentTemplate>,
    personas: Vec<Persona>,
    /// The open menu of a card.
    menu: Option<Entity<RowMenu>>,
    /// The question over the page.
    over: Entity<Overlays>,
    scroll: SmoothScroll,
    _redrawn: [Task<()>; 2],
}

impl RoutinesPage {
    pub fn new(state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let query = field("Search routines…", window, cx);
        cx.subscribe(&query, |_, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        })
        .detach();
        cx.observe(&state, |_, _, cx| cx.notify()).detach();
        let routines = state.read(cx).routines.clone();
        let changes = redrawn_by(routines.book(), cx);
        let ticks = cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(TELLS_TIME).await;
            if this.update(cx, |_, cx| cx.notify()).is_err() {
                return;
            }
        });
        let page = Self {
            state,
            routines,
            view: View::List,
            tab: Tab::Active,
            query,
            is_searching: false,
            templates: Vec::new(),
            personas: Vec::new(),
            menu: None,
            over: cx.new(|_| Overlays::on_page()),
            scroll: SmoothScroll::default(),
            _redrawn: [changes, ticks],
        };
        page.read_agents(cx);
        page
    }

    /// The question over the page.
    pub fn over(&self) -> &Entity<Overlays> {
        &self.over
    }

    /// Reads the ready-made agents. Without them there is only less to choose
    /// from.
    fn read_agents(&self, cx: &mut Context<Self>) {
        let state = self.state.read(cx);
        let (client, runtime) = (state.client.clone(), state.runtime.clone());
        let of = client.clone();
        let templates = ask(&runtime, ClientError::to_string, async move {
            of.agent_templates().await
        });
        let has_personas = state.lineup().features.personas;
        let personas = ask(&runtime, ClientError::to_string, async move {
            if has_personas {
                client.personas().await
            } else {
                Ok(Vec::new())
            }
        });
        cx.spawn(async move |this, cx| {
            let (templates, personas) = (templates.await, personas.await);
            let failed = [templates.as_ref().err(), personas.as_ref().err()];
            for why in failed.into_iter().flatten() {
                tracing::warn!(why, "the ready-made agents couldn't be read");
            }
            let _ = this.update(cx, |this, cx| {
                this.templates = templates.unwrap_or_default();
                this.personas = personas.unwrap_or_default();
                cx.notify();
            });
        })
        .detach();
    }

    fn show(&mut self, view: View, cx: &mut Context<Self>) {
        self.view = view;
        self.scroll.reset();
        cx.notify();
    }

    fn open(&mut self, routine_id: &str, cx: &mut Context<Self>) {
        self.show(View::Routine(routine_id.to_owned()), cx);
    }

    fn open_run(&mut self, run_id: &str, cx: &mut Context<Self>) {
        let book = self.routines.known();
        let Some(run) = book.run(run_id) else { return };
        let (state, id) = (self.state.clone(), run.id.clone());
        let view = cx.new(|cx| RunView::new(state, id, cx));
        let routine = run.routine_id.clone();
        self.show(View::Run { routine, view }, cx);
    }

    /// Opens the form with `routine` in it, which is a new one while it has no
    /// ID.
    fn fill_in(&mut self, routine: Routine, window: &mut Window, cx: &mut Context<Self>) {
        let (state, personas) = (self.state.clone(), self.personas.clone());
        let form = cx.new(|cx| RoutineForm::new(state, routine, personas, window, cx));
        let _done = cx.subscribe(&form, |this, _, done: &Done, cx| this.leave_form(done, cx));
        self.show(View::Form { form, _done }, cx);
    }

    fn leave_form(&mut self, done: &Done, cx: &mut Context<Self>) {
        let id = match done {
            Done::Saved(routine) => {
                self.routines.save((**routine).clone());
                routine.id.clone()
            }
            Done::Left(id) => id.clone(),
        };
        // The page of the one that was changed.
        if id.is_empty() {
            self.show(View::List, cx);
        } else {
            self.open(&id, cx);
        }
    }

    /// Asks whether to delete a routine.
    fn ask_to_delete(&self, routine: &Routine, window: &mut Window, cx: &mut Context<Self>) {
        const MESSAGE: &str = "Its run history will also be removed. This can't be undone.";
        let question = Question {
            title: format!("Delete \"{}\"?", routine.name).into(),
            message: Some(MESSAGE.into()),
            agree: "Delete".into(),
            is_destructive: true,
            ..Question::default()
        };
        let (this, id) = (cx.weak_entity(), routine.id.clone());
        let routines = self.routines.clone();
        let answer = move |_: SharedString, _: &mut Window, cx: &mut gpui::App| {
            routines.delete(&id);
            let _ = this.update(cx, |this, cx| {
                if matches!(&this.view, View::Routine(shown) if *shown == id) {
                    this.show(View::List, cx);
                }
            });
        };
        self.over
            .update(cx, |over, cx| over.ask(question, answer, window, cx));
    }
}

impl Render for RoutinesPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let column = Column {
            widest: 880.0,
            beside: 32.0,
            below: 56.0,
        };
        let room = f32::from(column.room(&self.state, window, cx));
        let scene = Scene::new(palette, self.routines.known());
        let content = match &self.view {
            View::List => self.list(room, &scene, window, cx),
            View::Form { form, .. } => {
                form.update(cx, |form, _| form.room = room);
                form.clone().into_any_element()
            }
            View::Routine(id) => match scene.book.routine(id).cloned() {
                Some(routine) => self.detail(&routine, room, &scene, window, cx),
                None => missing("Routine not found.", palette),
            },
            View::Run { routine, view } => {
                view.update(cx, |view, _| view.room = room);
                let name = scene
                    .book
                    .routine(routine)
                    .map(|routine| routine.name.clone());
                let back = kit::back(
                    format!("Back to {}", name.as_deref().unwrap_or("Routines")),
                    palette,
                    window,
                    cx,
                );
                let to = name.map(|_| routine.clone());
                let back = back.on_click(cx.listener(move |this, _, _, cx| match &to {
                    Some(routine) => this.open(routine, cx),
                    None => this.show(View::List, cx),
                }));
                div()
                    .child(kit::over_page(back))
                    .child(view.clone())
                    .into_any_element()
            }
        };
        let content = column.show(vec![content]);
        let page = page("routines", &self.scroll, content, palette, window, cx);
        div()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(coming("enter", 8.0, page))
            .child(self.over.clone())
    }
}

/// What shows for something that is gone.
fn missing(what: &'static str, palette: crate::theme::Palette) -> gpui::AnyElement {
    div()
        .p(px(32.0))
        .text_color(palette.dim())
        .child(label(what))
        .into_any_element()
}
