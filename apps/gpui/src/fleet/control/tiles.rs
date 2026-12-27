//! How an agent works, to change it there: what it may do without asking, its
//! effort and its budget (`fleet/card-controls.tsx`).

use std::future::Future;
use std::time::Duration;

use fleetify_client::protocol::SessionChange;
use fleetify_tokens::motion::easing;
use fleetify_viewmodel::agents::models::effort_label;
use fleetify_viewmodel::fleet::control::{Controls, EFFORTS};
use fleetify_viewmodel::sessions::CommandError;
use gpui::{
    div, prelude::*, px, Animation, AnimationExt as _, AnyElement, AnyWindowHandle, App, Context,
    Div, Entity, EventEmitter, Focusable as _, SharedString, Task, Window,
};
use gpui_base::input::{InputEvent, InputState};
use tokio::sync::oneshot;

use super::Held;
use crate::fleet::{colored, RED};
use crate::settings::parts::filled;
use crate::settings::select::{Select, Shape};
use crate::state::AppState;
use crate::theme::{curve, palette, Palette};
use crate::ui::button::faded;
use crate::ui::field::{field, show};
use crate::ui::motion::Hover;
use crate::ui::text::label;

const HOVERS: Duration = Duration::from_millis(150);
/// How long it says how a change went.
const NOTE_STAYS: Duration = Duration::from_millis(3200);
const NOTE_COMES: Duration = Duration::from_millis(200);

const SELECT: Shape = Shape {
    y: 0.0,
    before: 11.0,
    after: 14.0,
    radius: 6.0,
    size: 13.0,
    arrow: 0.0,
    mark: 0.0,
    is_mono: false,
    is_flat: false,
    is_wide: true,
};

struct Note {
    text: SharedString,
    is_bad: bool,
    nth: usize,
}

pub struct Tiles {
    state: Entity<AppState>,
    window: AnyWindowHandle,
    controls: Controls,
    mode: Option<Entity<Select>>,
    effort: Entity<Select>,
    cap: Entity<InputState>,
    /// How many changes are on their way. Each waits for the one before.
    underway: usize,
    /// Told once the last of them is done.
    last: Option<oneshot::Receiver<()>>,
    /// The cap that is on its way.
    capping: Option<Option<f64>>,
    note: Option<Note>,
    notes: usize,
    noting: Task<()>,
}

impl EventEmitter<Held> for Tiles {}

/// A limit as it is written in its field.
fn written(limit: Option<f64>) -> String {
    let limit = limit.filter(|limit| *limit > 0.0);
    limit.map_or_else(String::new, |limit| limit.to_string())
}

impl Tiles {
    pub fn new(
        state: Entity<AppState>,
        controls: Controls,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let overlays = state.read(cx).overlays.clone();
        let mode = (!controls.modes.is_empty()).then(|| {
            let modes = controls.modes.iter();
            let modes = modes.map(|mode| (mode.id.clone(), mode.label.clone().into()));
            let modes = modes.collect();
            let select =
                cx.new(|_| Select::new(overlays.clone(), "Permissions", SELECT, modes).bare());
            cx.observe(&select, |this, select, cx| {
                let picked = select.read(cx).value().map(str::to_owned);
                this.set_mode(picked, cx);
            })
            .detach();
            select
        });
        let levels = EFFORTS.iter();
        let levels = levels.map(|id| ((*id).to_owned(), effort_label(id).into()));
        let levels = levels.collect();
        let effort = cx.new(|_| Select::new(overlays, "Effort", SELECT, levels).bare());
        cx.observe(&effort, |this, select, cx| {
            let picked = select.read(cx).value().map(str::to_owned);
            this.set_effort(picked, cx);
        })
        .detach();
        let cap = field("no cap", window, cx);
        cap.update(cx, |cap, cx| {
            cap.set_value(written(controls.limit), window, cx);
        });
        cx.subscribe_in(&cap, window, Self::cap_changed).detach();
        let tiles = Self {
            state,
            window: window.window_handle(),
            controls,
            mode,
            effort,
            cap,
            underway: 0,
            last: None,
            capping: None,
            note: None,
            notes: 0,
            noting: Task::ready(()),
        };
        tiles.show_values(cx);
        tiles
    }

    /// Whether these are of the same agent, with the same to pick from.
    pub fn is_of(&self, controls: &Controls) -> bool {
        self.controls.id == controls.id && self.controls.modes == controls.modes
    }

    /// Takes how the agent works now.
    pub fn take(&mut self, controls: Controls, window: &mut Window, cx: &mut Context<Self>) {
        if self.controls == controls {
            return;
        }
        let is_new_limit = self.controls.limit != controls.limit;
        self.controls = controls;
        if is_new_limit && !self.is_typing(window, cx) {
            self.show_cap(window, cx);
        }
        self.show_values(cx);
        cx.notify();
    }

    /// Whether the cap has the keyboard.
    pub fn is_typing(&self, window: &Window, cx: &App) -> bool {
        self.cap.read(cx).focus_handle(cx).is_focused(window)
    }

    fn show_cap(&self, window: &mut Window, cx: &mut Context<Self>) {
        let limit = written(self.controls.limit);
        self.cap
            .update(cx, |cap, cx| cap.set_value(limit, window, cx));
    }

    fn show_values(&self, cx: &mut Context<Self>) {
        if let Some((select, mode)) = self.mode.as_ref().zip(self.controls.mode.as_ref()) {
            select.update(cx, |select, cx| select.show(&mode.id, cx));
        }
        self.effort
            .update(cx, |select, cx| select.show(&self.controls.effort, cx));
    }

    // ── What the user changes ──

    fn set_mode(&mut self, picked: Option<String>, cx: &mut Context<Self>) {
        let is = self.controls.mode.as_ref().map(|mode| &mode.id);
        let Some(picked) = picked.filter(|picked| Some(picked) != is) else {
            return;
        };
        let mode = self.controls.modes.iter().find(|mode| mode.id == picked);
        let says = mode.map_or(picked.clone(), |mode| mode.label.clone());
        let change = SessionChange {
            permission_mode: Some(picked),
            ..SessionChange::default()
        };
        self.change(change, format!("Permissions: {says}"), cx);
    }

    fn set_effort(&mut self, picked: Option<String>, cx: &mut Context<Self>) {
        // One that isn't on offer here shows as the first.
        let is = EFFORTS.iter().find(|level| **level == self.controls.effort);
        let is = is.unwrap_or(&EFFORTS[0]);
        let Some(picked) = picked.filter(|picked| picked != is) else {
            return;
        };
        let says = format!("Effort: {}", effort_label(&picked));
        let change = SessionChange {
            effort: Some(picked),
            ..SessionChange::default()
        };
        self.change(change, says, cx);
    }

    fn change(&mut self, change: SessionChange, says: String, cx: &mut Context<Self>) {
        if self.underway > 0 {
            return self.show_values(cx);
        }
        let (vm, id) = (self.state.read(cx).vm.clone(), self.controls.id.clone());
        let changes = async move { vm.set_up(&id, change).await };
        self.carry_out(changes, says, |_, _, _, _| {}, cx);
    }

    fn cap_changed(
        &mut self,
        cap: &Entity<InputState>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            InputEvent::Change => {
                let text = cap.read(cx).value();
                let is_number = |letter: &char| letter.is_ascii_digit() || *letter == '.';
                let number: String = text.chars().filter(is_number).collect();
                if number != *text {
                    cap.update(cx, |cap, cx| cap.set_value(number, window, cx));
                }
            }
            InputEvent::PressEnter { .. } => window.blur(cx),
            InputEvent::Blur => self.set_cap(cx),
            InputEvent::Focus => cx.emit(Held),
        }
    }

    /// Sets the cap that is typed, if that is another one.
    pub fn set_cap(&mut self, cx: &mut Context<Self>) {
        let text = self.cap.read(cx).value();
        let limit = match &*text {
            "" => None,
            text => match text.parse::<f64>() {
                Ok(limit) if limit > 0.0 => Some(limit),
                _ => return,
            },
        };
        if limit == self.capping.unwrap_or(self.controls.limit) {
            return;
        }
        let says = limit.map_or("No cap".to_owned(), |limit| format!("Cap set to ${limit}"));
        self.capping = Some(limit);
        let (vm, id) = (self.state.read(cx).vm.clone(), self.controls.id.clone());
        let changes = async move { vm.set_budget(&id, limit).await };
        let sent = text.clone();
        let done =
            move |this: &mut Self, is_set: bool, window: &mut Window, cx: &mut Context<_>| {
                if is_set {
                    this.controls.limit = limit;
                }
                // Another one may have been typed since.
                if this.capping.take_if(|capping| *capping == limit).is_none() {
                    return;
                }
                let is_left = !this.is_typing(window, cx) && this.cap.read(cx).value() == sent;
                if !is_set && is_left {
                    this.show_cap(window, cx);
                }
            };
        self.carry_out(changes, says, done, cx);
    }

    /// Changes something once the change before it is done, whether this still
    /// shows then or not.
    fn carry_out(
        &mut self,
        changes: impl Future<Output = Result<(), CommandError>> + Send + 'static,
        says: String,
        then: impl FnOnce(&mut Self, bool, &mut Window, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        self.underway += 1;
        let (done, is_done) = oneshot::channel();
        let before = self.last.replace(is_done);
        let done = self.state.read(cx).runtime.spawn(async move {
            if let Some(before) = before {
                // It only fails if that one ended early, which is as good.
                let _ = before.await;
            }
            let changed = changes.await;
            drop(done);
            changed
        });
        let window = self.window;
        cx.spawn(async move |this, cx| {
            let done = done.await;
            let changed = |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                this.underway -= 1;
                then(this, matches!(done, Ok(Ok(()))), window, cx);
                match done {
                    Ok(Ok(())) => this.say(says, false, cx),
                    Ok(Err(error)) => this.say(error.to_string(), true, cx),
                    Err(error) => {
                        tracing::error!(%error, "a command ended");
                        this.say("That did not work", true, cx);
                    }
                }
                // What couldn't be changed shows as it is.
                this.show_values(cx);
            };
            // Neither the window nor this may be there any more.
            let _ = window.update(cx, |_, window, cx| {
                this.update(cx, |this, cx| changed(this, window, cx))
            });
        })
        .detach();
    }

    fn say(&mut self, text: impl Into<SharedString>, is_bad: bool, cx: &mut Context<Self>) {
        self.notes += 1;
        self.note = Some(Note {
            text: text.into(),
            is_bad,
            nth: self.notes,
        });
        cx.notify();
        self.noting = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(NOTE_STAYS).await;
            let _ = this.update(cx, |this, cx| {
                this.note = None;
                cx.notify();
            });
        });
    }

    // ── What it shows ──

    fn tile(
        &self,
        name: &'static str,
        value: AnyElement,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        window.with_id(name, |window| {
            let hover = Hover::of("hover", window, cx);
            let fill = if hover.is_on(cx) {
                filled(palette)
            } else {
                palette.srf()
            };
            let fill = faded("fill", fill, HOVERS, window, cx);
            div()
                .id(name)
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .h(px(51.25))
                .gap(px(3.0))
                .pt(px(6.0))
                .px(px(8.0))
                .pb(px(7.0))
                .rounded(px(8.0))
                .cursor_pointer()
                .bg(fill)
                .on_hover(hover.listen())
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .h(px(15.75))
                        .text_size(px(10.5))
                        .text_color(palette.ghost())
                        .child(label(name).spacing(0.02)),
                )
                .child(value)
        })
    }

    fn budget(&self, palette: Palette, cx: &mut Context<Self>) -> Div {
        let used = format!("${:.2} of", self.controls.used);
        div()
            .flex()
            .items_center()
            .min_w_0()
            .h(px(19.5))
            .gap(px(4.0))
            .child(
                div()
                    .flex_none()
                    .text_size(px(12.0))
                    .text_color(palette.dim())
                    .child(label(used).tabular()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .cursor_text()
                    .text_size(px(10.5))
                    .text_color(palette.high())
                    .child(show(&self.cap, palette, cx)),
            )
    }

    fn noted(&self, palette: Palette) -> Option<impl IntoElement> {
        let note = self.note.as_ref()?;
        let color = if note.is_bad {
            colored(RED)
        } else {
            palette.med()
        };
        let comes = Animation::new(NOTE_COMES).with_easing(curve(easing::EASE));
        let note = div()
            .flex()
            .text_size(px(11.5))
            .text_color(color)
            .child(label(note.text.clone()).cut())
            .with_animation(("note", note.nth), comes, |note, come| note.opacity(come));
        Some(note)
    }
}

impl Render for Tiles {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let mode = self.mode.clone().map(|mode| {
            self.tile("Permissions", mode.into_any_element(), palette, window, cx)
                .into_any_element()
        });
        let effort = self.effort.clone().into_any_element();
        let effort = self
            .tile("Effort", effort, palette, window, cx)
            .into_any_element();
        let budget = self.budget(palette, cx).into_any_element();
        let budget = self
            .tile("Budget", budget, palette, window, cx)
            .into_any_element();
        // There is room for three, also where there are only two.
        let empty = mode.is_none().then(|| div().flex_1().into_any_element());
        let tiles = mode.into_iter().chain([effort, budget]).chain(empty);
        div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(div().flex().gap(px(6.0)).children(tiles))
            .children(self.noted(palette))
    }
}
