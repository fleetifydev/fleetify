//! What Fleet keeps about the user, to read and to put right
//! (`FleetMemoryCard`).

use std::future::Future;

use fleetify_client::protocol::UserMemory;
use fleetify_client::ClientError;
use gpui::{
    div, prelude::*, px, relative, AnyElement, Context, Div, Entity, FontWeight, Hsla,
    SharedString, Stateful, Subscription, Task, Window,
};
use gpui_base::input::{Escape, InputEvent, InputState};

use super::parts::Kit;
use crate::assets::Icon;
use crate::fleet::{colored, BLUE};
use crate::settings::parts::line;
use crate::state::AppState;
use crate::theme::{hsla, Palette};
use crate::ui::button::{pressable, ringed};
use crate::ui::field::{field, hinted};
use crate::ui::icon::icon;
use crate::ui::text::{label, paragraph};
use crate::ui::tooltip::titled;

/// How many are read at most.
const MOST: u32 = 200;
const NOTHING: &str = "Nothing yet. Tell Fleet about yourself in chat (\"remember that…\") or \
                       add a note below.";

const UNREAD: &str = "Couldn't read what Fleet knows.";

struct Correcting {
    id: String,
    field: Entity<InputState>,
    _done: Subscription,
}

pub struct Memory {
    state: Entity<AppState>,
    is_open: bool,
    /// What it keeps, once that is read.
    kept: Option<Vec<UserMemory>>,
    /// The last read failed.
    is_unread: bool,
    correcting: Option<Correcting>,
    is_adding: bool,
    title: Entity<InputState>,
    detail: Entity<InputState>,
    /// A new one is being saved.
    is_saving: bool,
    reading: Option<Task<()>>,
    /// How often this app has changed them, and how many changes are under way.
    changes: usize,
    under_way: usize,
    /// They are read again once no change is under way.
    is_due: bool,
    room: f32,
}

impl Memory {
    pub fn new(state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let title = field("Title (e.g. Prefers Rust)", window, cx);
        let detail = field("Detail (one sentence)", window, cx);
        cx.subscribe_in(&detail, window, |this, _, event, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.add(window, cx);
            }
        })
        .detach();
        Self {
            state,
            is_open: false,
            kept: None,
            is_unread: false,
            correcting: None,
            is_adding: false,
            title,
            detail,
            is_saving: false,
            reading: None,
            changes: 0,
            under_way: 0,
            is_due: false,
            room: 0.0,
        }
    }

    pub fn set_room(&mut self, room: f32) {
        self.room = room;
    }

    // ── What is kept ──

    fn read(&mut self, cx: &mut Context<Self>) {
        // What is read during a change may be from before it.
        self.is_due = self.under_way > 0;
        if self.is_due {
            return;
        }
        let (client, runtime) = self.core(cx);
        let changes = self.changes;
        let read = runtime.spawn(async move { client.user_memory(MOST).await });
        self.reading = Some(cx.spawn(async move |this, cx| {
            let read = read.await;
            let _ = this.update(cx, |this, cx| {
                this.reading = None;
                // The list may be from before the change.
                if this.changes != changes {
                    return this.read(cx);
                }
                this.is_unread = !matches!(read, Ok(Ok(_)));
                match read {
                    Ok(Ok(kept)) => this.kept = Some(kept),
                    Ok(Err(error)) => tracing::warn!(%error, "couldn't read what Fleet keeps"),
                    Err(error) => tracing::error!(%error, "a read ended"),
                }
                cx.notify();
            });
        }));
    }

    fn core(&self, cx: &gpui::App) -> (fleetify_client::Client, tokio::runtime::Handle) {
        let state = self.state.read(cx);
        (state.client.clone(), state.runtime.clone())
    }

    /// Carries out a change, and then does what `done` does with whether it
    /// was made. Says that it `failed` if it wasn't.
    fn change<T: Send + 'static>(
        &mut self,
        change: impl Future<Output = Result<T, ClientError>> + Send + 'static,
        failed: &'static str,
        done: impl FnOnce(&mut Self, bool, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.changes += 1;
        self.under_way += 1;
        let changed = self.state.read(cx).runtime.spawn(change);
        cx.spawn_in(window, async move |this, cx| {
            let why = match changed.await {
                Ok(Ok(_)) => None,
                Ok(Err(error)) => Some(error.to_string()),
                Err(error) => Some(error.to_string()),
            };
            let _ = this.update_in(cx, |this, window, cx| {
                this.under_way -= 1;
                done(this, why.is_none(), window, cx);
                if this.is_due {
                    this.read(cx);
                }
                if let Some(why) = why {
                    tracing::warn!(%why, "couldn't change what Fleet keeps");
                    let overlays = this.state.read(cx).overlays.clone();
                    overlays.update(cx, |overlays, cx| overlays.tell(failed, why, window, cx));
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// What was shown before it was made: if it wasn't, what holds is read.
    fn hold(&mut self, is_made: bool, _: &mut Window, cx: &mut Context<Self>) {
        if !is_made {
            self.read(cx);
        }
    }

    fn forget(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(kept) = &mut self.kept {
            kept.retain(|one| one.id != id);
        }
        let (client, id) = (self.core(cx).0, id.to_owned());
        self.change(
            async move { client.forget_user_memory(&id).await },
            "Couldn't forget it",
            Self::hold,
            window,
            cx,
        );
    }

    fn correct(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let kept = self.kept.iter().flatten().find(|one| one.id == id);
        let Some(content) = kept.map(|one| one.content.clone()) else {
            return;
        };
        let field = field("", window, cx);
        field.update(cx, |field, cx| {
            field.set_value(content, window, cx);
            field.focus(window, cx);
        });
        // It goes to its end once that has a place, which is after it is drawn.
        let ends = field.downgrade();
        window.on_next_frame(move |window, _| {
            window.on_next_frame(move |_, cx| {
                let _ = ends.update(cx, |field, cx| {
                    let end = field.value().len();
                    field.set_selected_range(end..end, cx);
                });
            });
        });
        let done = cx.subscribe_in(&field, window, |this, _, event, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.save_correction(window, cx);
            }
        });
        self.correcting = Some(Correcting {
            id: id.to_owned(),
            field,
            _done: done,
        });
        cx.notify();
    }

    fn save_correction(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(correcting) = &self.correcting else {
            return;
        };
        let content = correcting.field.read(cx).value().trim().to_owned();
        if content.is_empty() {
            return;
        }
        let id = correcting.id.clone();
        self.correcting = None;
        let kept = self.kept.iter_mut().flatten().find(|one| one.id == id);
        if let Some(one) = kept {
            one.content.clone_from(&content);
        }
        let client = self.core(cx).0;
        self.change(
            async move { client.correct_user_memory(&id, &content).await },
            "Couldn't correct it",
            Self::hold,
            window,
            cx,
        );
    }

    fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let title = self.title.read(cx).value().trim().to_owned();
        let detail = self.detail.read(cx).value().trim().to_owned();
        if title.is_empty() || detail.is_empty() || self.is_saving {
            return;
        }
        self.is_saving = true;
        let client = self.core(cx).0;
        let done = |this: &mut Self, is_made: bool, window: &mut Window, cx: &mut Context<Self>| {
            this.is_saving = false;
            // What couldn't be added stays, to be tried again.
            if is_made {
                this.stop_adding(window, cx);
                this.read(cx);
            }
        };
        self.change(
            async move { client.add_user_memory(&title, &detail).await },
            "Couldn't save it",
            done,
            window,
            cx,
        );
    }

    fn stop_adding(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.is_adding = false;
        for field in [&self.title, &self.detail] {
            field.update(cx, |field, cx| field.set_value("", window, cx));
        }
        cx.notify();
    }

    // ── What it looks like ──

    fn input(
        &self,
        input: &Entity<InputState>,
        size: f32,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        div()
            .rounded(px(6.0))
            .border_1()
            .border_color(line(palette))
            .bg(gpui::white().opacity(0.04))
            .text_size(px(size))
            .child(hinted(input, palette.high().opacity(0.5), palette, cx))
    }

    fn one(
        &self,
        one: &UserMemory,
        kit: &Kit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let key = SharedString::from(format!("memory {}", one.id));
        window.with_id(key.clone(), |window| {
            let correcting = self.correcting.as_ref().filter(|this| this.id == one.id);
            // The part's sides, the card's own and its lines, and what is
            // pressed at its end.
            let ends = if correcting.is_some() { 24.0 } else { 47.0 };
            let room = kit.room - 28.0 - 18.0 - 2.0 - ends;
            let palette = kit.palette;
            let text = match correcting {
                Some(correcting) => self
                    .corrects(&correcting.field, palette, window, cx)
                    .into_any_element(),
                None => div()
                    .text_size(px(11.0))
                    .line_height(relative(1.45))
                    .text_color(palette.low())
                    .child(paragraph(one.content.clone()).within(px(room)))
                    .into_any_element(),
            };
            let (corrects, forgets) = (one.id.clone(), one.id.clone());
            let correct = correcting.is_none().then(|| {
                let blue = colored(BLUE);
                sign(
                    "Correct this",
                    Icon::Pencil,
                    11.0,
                    blue,
                    palette,
                    window,
                    cx,
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.correct(&corrects, window, cx);
                }))
            });
            let red = hsla(palette.theme.color.error.text);
            let forget = sign("Forget this", Icon::Trash2, 12.0, red, palette, window, cx)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.forget(&forgets, window, cx);
                }));
            div()
                .id(key)
                .flex()
                .items_start()
                .gap(px(8.0))
                .py(px(7.0))
                .px(px(9.0))
                .rounded(px(7.0))
                .border_1()
                .border_color(line(palette))
                .bg(palette.fg(0.03))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .child(named(one, palette))
                        .child(text),
                )
                .children(correct)
                .child(forget)
                .into_any_element()
        })
    }

    fn corrects(
        &self,
        field: &Entity<InputState>,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let save = solid("Save", palette, window, cx)
            .py(px(3.0))
            .px(px(9.0))
            .rounded(px(5.0))
            .text_size(px(10.5))
            .on_click(cx.listener(|this, _, window, cx| this.save_correction(window, cx)));
        let cancel = outlined("Cancel", palette, window, cx)
            .py(px(3.0))
            .px(px(9.0))
            .rounded(px(5.0))
            .text_size(px(10.5))
            .on_click(cx.listener(|this, _, _, cx| {
                this.correcting = None;
                cx.notify();
            }));
        div()
            .flex()
            .flex_col()
            .gap(px(5.0))
            // With what is under the title, three.
            .mt(px(1.0))
            .child(
                self.input(field, 11.0, palette, cx)
                    .py(px(5.0))
                    .px(px(8.0))
                    .capture_action(cx.listener(|this, _: &Escape, _, cx| {
                        cx.stop_propagation();
                        this.correcting = None;
                        cx.notify();
                    })),
            )
            .child(div().flex().gap(px(5.0)).child(save).child(cancel))
    }

    fn adds(
        &self,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        if !self.is_adding {
            return ringed(pressable("add", "Add a memory"), "add", 6.0, window, cx)
                .self_start()
                .gap(px(5.0))
                .mt(px(2.0))
                .py(px(4.0))
                .px(px(8.0))
                .rounded(px(6.0))
                .border_1()
                .border_dashed()
                .border_color(line(palette))
                .text_size(px(11.0))
                .text_color(palette.low())
                .child(icon(Icon::Plus, 11.0))
                .child(label("Add a memory"))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.is_adding = true;
                    cx.notify();
                }))
                .into_any_element();
        }
        let save = solid("Save", palette, window, cx)
            .py(px(5.0))
            .px(px(11.0))
            .rounded(px(6.0))
            .text_size(px(11.0))
            .on_click(cx.listener(|this, _, window, cx| this.add(window, cx)));
        let cancel = outlined("Cancel", palette, window, cx)
            .py(px(5.0))
            .px(px(11.0))
            .rounded(px(6.0))
            .text_size(px(11.0))
            .on_click(cx.listener(|this, _, window, cx| this.stop_adding(window, cx)));
        let input = |field| {
            self.input(field, 11.5, palette, cx)
                .pt(px(7.0))
                .pb(px(5.0))
                .px(px(9.0))
        };
        let inputs = [&self.title, &self.detail].map(input);
        div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .mt(px(2.0))
            // It is not for the page beside the panel.
            .capture_action(|_: &Escape, _, cx| cx.stop_propagation())
            .children(inputs)
            .child(div().flex().gap(px(6.0)).child(save).child(cancel))
            .into_any_element()
    }

    fn body(&self, kit: &Kit, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = kit.palette;
        let quiet = |size: f32| div().text_size(px(size)).text_color(palette.ghost());
        let kept: Vec<_> = match &self.kept {
            None => {
                let says = if self.is_unread { UNREAD } else { "Loading…" };
                vec![quiet(11.0).child(label(says)).into_any_element()]
            }
            Some(kept) if kept.is_empty() => {
                let says = paragraph(NOTHING).within(px(kit.room - 28.0));
                vec![quiet(11.5)
                    .line_height(relative(1.5))
                    .child(says)
                    .into_any_element()]
            }
            Some(kept) => {
                let all = kept.iter();
                all.map(|one| self.one(one, kit, window, cx)).collect()
            }
        };
        div()
            .mt(px(9.0))
            .flex()
            .flex_col()
            .gap(px(7.0))
            .children(kept)
            .child(self.adds(palette, window, cx))
    }
}

/// Its title, what kind it is, and whether Fleet learned it by itself.
fn named(one: &UserMemory, palette: Palette) -> impl IntoElement {
    let badge = |color: Hsla| {
        div()
            .flex()
            .flex_none()
            .items_center()
            .text_size(px(8.5))
            .font_weight(FontWeight::BOLD)
            .text_color(color)
    };
    let learned = (one.source == "auto").then(|| {
        let badge = badge(colored(BLUE))
            .id("learned")
            .gap(px(2.0))
            .child(icon(Icon::Sparkles, 8.0))
            .child(label("AUTO").spacing(0.06));
        titled(badge, "Fleet learned this automatically")
    });
    div()
        .flex()
        .items_center()
        .gap(px(6.0))
        .mb(px(2.0))
        .child(
            div()
                .flex()
                .min_w_0()
                .text_size(px(11.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(palette.high())
                .child(label(one.title.clone()).cut()),
        )
        .child(
            badge(palette.ghost())
                .px(px(4.0))
                .rounded(px(4.0))
                .border_1()
                .border_color(line(palette))
                .child(label(one.kind.to_uppercase()).spacing(0.06)),
        )
        .children(learned)
}

/// A sign to press, which takes `color` under the pointer.
fn sign(
    name: &'static str,
    which: Icon,
    size: f32,
    color: Hsla,
    palette: Palette,
    window: &mut Window,
    cx: &mut Context<Memory>,
) -> Stateful<Div> {
    ringed(titled(pressable(name, name), name), name, 0.0, window, cx)
        .flex_none()
        .p(px(2.0))
        .text_color(palette.ghost())
        .hover(|style| style.text_color(color))
        .child(icon(which, size))
}

fn solid(
    name: &'static str,
    _: Palette,
    window: &mut Window,
    cx: &mut Context<Memory>,
) -> Stateful<Div> {
    ringed(pressable(name, name), name, 5.0, window, cx)
        .flex_none()
        .bg(colored(BLUE))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(colored(0x000a_0a0a))
        .child(label(name))
}

fn outlined(
    name: &'static str,
    palette: Palette,
    window: &mut Window,
    cx: &mut Context<Memory>,
) -> Stateful<Div> {
    ringed(pressable(name, name), name, 5.0, window, cx)
        .flex_none()
        .border_1()
        .border_color(line(palette))
        .text_color(palette.low())
        .child(label(name))
}

impl Render for Memory {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = crate::theme::palette(window, cx);
        let kit = Kit::new(palette, self.room, cx);
        let count = self.kept.as_ref().map_or(0, Vec::len);
        let name = "What Fleet knows about you";
        let head = kit
            .fold(name, Icon::Sparkles, count, self.is_open, window, cx)
            .on_click(cx.listener(|this, _, _, cx| {
                this.is_open = !this.is_open;
                if this.is_open && this.kept.is_none() && this.reading.is_none() {
                    this.is_unread = false;
                    this.read(cx);
                }
                cx.notify();
            }));
        let body = self.is_open.then(|| self.body(&kit, window, cx));
        kit.part().child(head).children(body)
    }
}
