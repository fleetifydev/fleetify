//! What the agent of a session remembers
//! (`workspace/panes/memories-view.tsx`).

use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use fleetify_host::session_memories::SessionMemories;
use fleetify_tokens::motion::easing;
use fleetify_viewmodel::draft;
use fleetify_viewmodel::workspace::memories::{
    Memories, MemoriesLook, MemoryCard, MemoryKind, MemorySection, MemoryTone, NOTHING,
    NOTHING_TEXT, SEARCH_HINT, TEXT_HINT, TITLE_HINT,
};
use gpui::{
    div, prelude::*, px, relative, AnyElement, App, Context, Div, Entity, Focusable as _,
    FontWeight, Hsla, MouseButton, SharedString, Stateful, Task, Window,
};
use gpui_base::input::{Enter, Escape, InputEvent, InputState};
use gpui_base::motion::transition;

use super::selecting::Selecting;
use super::tasks::measured;
use super::{empty, head_button, small_button};
use crate::assets::{mono, Icon};
use crate::chat::ink::{whole, Ink, Kept, Measure};
use crate::chat::markdown::markdown;
use crate::state::AppState;
use crate::theme::{hsla, palette, Palette};
use crate::ui::body::{BodyField, Look, Written};
use crate::ui::button::{own_focus, pressable, ringed};
use crate::ui::collapse::collapse;
use crate::ui::field::{field, hinted};
use crate::ui::icon::icon;
use crate::ui::mark::{spinner, turning};
use crate::ui::motion::over;
use crate::ui::scroll::{thumb, SmoothScroll};
use crate::ui::text::{label, paragraph};
use crate::ui::tooltip::titled;

const BESIDE: f32 = 12.0;
const BEFORE: f32 = 29.0;
const AFTER: f32 = 14.0;
/// How high the text of a file is at most.
const HIGHEST: f32 = 420.0;
const TURNS: Duration = Duration::from_millis(160);
/// How long the bin asks whether it is meant.
const ASKS: Duration = Duration::from_millis(2500);
/// The editor of a note that isn't there yet.
const NEW: &str = "";

pub struct MemoriesView {
    state: Entity<AppState>,
    session: String,
    /// None beside a session that isn't started yet.
    memories: Option<SessionMemories>,
    now: Arc<Memories>,
    search: Entity<InputState>,
    opened: HashSet<String>,
    /// What is being written, by the card's key.
    editors: HashMap<String, Editor>,
    /// The card whose bin was pressed once.
    asks: Option<(String, Task<()>)>,
    selecting: Selecting,
    kept: Rc<Kept>,
    scroll: SmoothScroll,
    /// How far the text of each file is scrolled.
    texts: HashMap<String, SmoothScroll>,
    width: f32,
    _follows: Option<Task<()>>,
}

struct Editor {
    kind: MemoryKind,
    title: Option<Entity<InputState>>,
    text: Entity<BodyField>,
    /// What a file held before.
    before: String,
    is_saving: bool,
}

impl MemoriesView {
    pub fn new(
        state: Entity<AppState>,
        session: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search = field(SEARCH_HINT, window, cx);
        cx.subscribe(&search, |_, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        })
        .detach();
        let memories = (session != draft::ID).then(|| {
            let state = state.read(cx);
            SessionMemories::new(state.client.clone(), state.runtime.clone(), session)
        });
        let mut now = Arc::default();
        let follows = memories.as_ref().map(|memories| {
            let mut changes = memories.watch();
            now = changes.borrow_and_update().clone();
            cx.spawn(async move |this, cx| {
                while changes.changed().await.is_ok() {
                    let now = changes.borrow_and_update().clone();
                    let told = this.update(cx, |this: &mut Self, cx| {
                        this.now = now;
                        cx.notify();
                    });
                    if told.is_err() {
                        return;
                    }
                }
            })
        });
        Self {
            state,
            session: session.to_owned(),
            memories,
            now,
            search,
            opened: HashSet::new(),
            editors: HashMap::new(),
            asks: None,
            selecting: Selecting::new(cx),
            kept: Rc::default(),
            scroll: SmoothScroll::default(),
            texts: HashMap::new(),
            width: 0.0,
            _follows: follows,
        }
    }

    /// They show again: something may have changed them.
    pub fn come_back(&self) {
        if let Some(memories) = &self.memories {
            memories.read_anew();
        }
    }

    /// What is beside the panel's buttons.
    pub fn options(&self, palette: Palette, cx: &mut Context<Self>) -> Option<Div> {
        self.memories.as_ref()?;
        let is_writing = self.editors.contains_key(NEW);
        let add = head_button("New memory", Icon::Plus, 16.0, is_writing, palette).on_click(
            cx.listener(|this, _, window, cx| {
                if this.editors.remove(NEW).is_none() {
                    this.write_new(window, cx);
                }
                cx.notify();
            }),
        );
        let again = if self.now.is_loading {
            div()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(28.0))
                .child(turning(
                    Icon::RefreshCw,
                    14.0,
                    palette.dim(),
                    Duration::from_millis(800),
                ))
                .into_any_element()
        } else {
            head_button("Refresh", Icon::RefreshCw, 14.0, false, palette)
                .on_click(cx.listener(|this, _, _, _| {
                    if let Some(memories) = &this.memories {
                        memories.read();
                    }
                }))
                .into_any_element()
        };
        Some(div().flex().gap(px(4.0)).child(add).child(again))
    }

    fn write_new(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.write(NEW, MemoryKind::Note, "", "", window, cx);
    }

    /// Opens the editor of a card.
    fn write(
        &mut self,
        key: &str,
        kind: MemoryKind,
        title: &str,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let look = look_of(kind);
        let body = cx.new(|cx| BodyField::new(look, window, cx));
        body.update(cx, |body, cx| body.write(text.to_owned(), window, cx));
        cx.subscribe(&body, |_, _, _: &Written, cx| cx.notify())
            .detach();
        let title = (kind == MemoryKind::Note).then(|| {
            let field = field(TITLE_HINT, window, cx);
            field.update(cx, |field, cx| {
                field.set_value(title.to_owned(), window, cx);
            });
            cx.subscribe(&field, |_, _, event, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            })
            .detach();
            field
        });
        let focus = match &title {
            Some(title) => title.read(cx).focus_handle(cx),
            None => body.read(cx).focus_handle(cx),
        };
        // It isn't there before the next frame.
        window.on_next_frame(move |window, cx| focus.focus(window, cx));
        let editor = Editor {
            kind,
            title,
            text: body,
            before: text.to_owned(),
            is_saving: false,
        };
        self.editors.insert(key.to_owned(), editor);
        cx.notify();
    }

    fn cancel(&mut self, key: &str, cx: &mut Context<Self>) {
        self.editors.remove(key);
        cx.notify();
    }

    fn save(&mut self, key: &str, cx: &mut Context<Self>) {
        let (Some(memories), Some(editor)) = (&self.memories, self.editors.get_mut(key)) else {
            return;
        };
        if !editor.can_save(cx) {
            return;
        }
        let text = editor.text.read(cx).text(cx);
        let title = editor.title.as_ref();
        let title = title.map(|title| title.read(cx).value().to_string());
        let title = title.unwrap_or_default();
        editor.is_saving = true;
        // Another one may be there by the time that it is saved.
        let shown = editor.text.entity_id();
        let (kind, memories) = (editor.kind, memories.clone());
        let key = key.to_owned();
        cx.spawn(async move |this, cx| {
            let of = (key != NEW).then_some(&*key);
            let is_saved = memories.save(kind, of, &title, &text).await;
            let _ = this.update(cx, |this, cx| {
                let editor = this.editors.get_mut(&key);
                let Some(editor) = editor.filter(|editor| editor.text.entity_id() == shown) else {
                    return;
                };
                if is_saved {
                    this.editors.remove(&key);
                } else {
                    editor.is_saving = false;
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Asks whether it is meant, and deletes it once it is pressed again.
    fn delete(&mut self, card: &MemoryCard, cx: &mut Context<Self>) {
        let Some(memories) = &self.memories else {
            return;
        };
        if self.asks.as_ref().is_some_and(|(key, _)| *key == card.key) {
            self.asks = None;
            memories.delete(card.kind, &card.key);
        } else {
            let over = cx.spawn(async move |this, cx| {
                cx.background_executor().timer(ASKS).await;
                let _ = this.update(cx, |this, cx| {
                    this.asks = None;
                    cx.notify();
                });
            });
            self.asks = Some((card.key.clone(), over));
        }
        cx.notify();
    }

    // ── What it looks like ──

    fn editor(
        &self,
        key: &str,
        editor: &Editor,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let is_file = editor.kind != MemoryKind::Note;
        let can_save = editor.can_save(cx);
        let says = if editor.is_saving {
            "Saving…"
        } else {
            "Save"
        };
        let (saves, cancels) = (key.to_owned(), key.to_owned());
        let bar = div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .child(
                div()
                    .flex_1()
                    .text_size(px(11.5))
                    .text_color(palette.ghost())
                    .child(label("Ctrl+Enter to save")),
            )
            .child(
                small_button("Cancel", "Cancel", false, palette)
                    .on_click(cx.listener(move |this, _, _, cx| this.cancel(&cancels, cx))),
            )
            .child({
                let save = small_button("Save", says, true, palette);
                if can_save {
                    save.on_click(cx.listener(move |this, _, _, cx| this.save(&saves, cx)))
                } else {
                    save.opacity(0.6).cursor_default()
                }
            });
        let title = editor.title.as_ref().map(|title| {
            div()
                .flex()
                .items_center()
                .h(px(28.0))
                .px(px(4.0))
                .text_size(px(13.5))
                .font_weight(FontWeight::SEMIBOLD)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(hinted(title, palette.dim(), palette, cx)),
                )
        });
        let (saves, cancels) = (key.to_owned(), key.to_owned());
        let whole = div()
            .id(SharedString::from(format!("editor {key}")))
            .flex()
            .flex_col()
            .w_full()
            .gap(px(6.0))
            // It isn't for the texts around it.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .capture_action(cx.listener(move |this, _: &Escape, _, cx| {
                cx.stop_propagation();
                this.cancel(&cancels, cx);
            }))
            .capture_action(cx.listener(move |this, enter: &Enter, _, cx| {
                if enter.secondary {
                    cx.stop_propagation();
                    this.save(&saves, cx);
                }
            }))
            .children(title)
            .child(editor.text.clone())
            .child(bar);
        if is_file {
            return whole;
        }
        whole
            .p(px(10.0))
            .rounded(px(12.0))
            .border_1()
            .border_color(hsla(palette.theme.color.border.strong))
            .bg(hsla(palette.theme.color.surface.sidebar))
    }

    fn card(
        &mut self,
        nth: usize,
        card: &MemoryCard,
        ink: &Ink,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = ink.palette;
        let editor = self.editors.get(&card.key);
        if let (MemoryKind::Note, Some(editor)) = (card.kind, editor) {
            return self
                .editor(&card.key, editor, palette, cx)
                .into_any_element();
        }
        let is_editing = editor.is_some();
        let is_open = is_editing || self.opened.contains(&card.key);
        let key = SharedString::from(card.key.clone());
        window.with_id(key.clone(), |window| {
            let part = if is_open { 1.0 } else { 0.0 };
            let turned = transition("turned", part, over(TURNS, easing::EASE), window, cx);
            let within = own_focus("within", window, cx);
            let head = self.head(&key, card, is_open, turned, palette, window, cx);
            let asks = self
                .asks
                .as_ref()
                .is_some_and(|(asks, _)| *asks == card.key);
            let is_lit = asks || within.contains_focused(window, cx);
            let actions = self.actions(card, is_editing, asks, palette, cx);
            let actions = actions
                .opacity(if is_lit { 1.0 } else { 0.0 })
                .group_hover(key.clone(), |actions| actions.opacity(1.0));
            // It is made once it was opened.
            let was_opened = is_open || self.texts.contains_key(&card.key);
            let body = was_opened.then(|| {
                let ink = ink.of_item(nth, None);
                let scroll = self.texts.entry(card.key.clone()).or_default().clone();
                let body = match self.editors.get(&card.key) {
                    Some(editor) => self
                        .editor(&card.key, editor, palette, cx)
                        .into_any_element(),
                    None => shown(card, &scroll, &ink, window, cx).into_any_element(),
                };
                let body = div().pl(px(BEFORE)).pr(px(AFTER)).pb(px(13.0)).child(body);
                collapse("body", is_open, body, window, cx)
            });
            div()
                .id(key.clone())
                .group(key)
                .track_focus(&within)
                .flex_none()
                .w_full()
                .rounded(px(11.0))
                .bg(palette.fg(if is_open { 0.055 } else { 0.04 }))
                .when(!is_open, |card| {
                    card.hover(|card| card.bg(palette.fg(0.06)))
                })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .child(div().flex_1().min_w_0().child(head))
                        .child(actions),
                )
                .children(body)
                .into_any_element()
        })
    }

    #[expect(clippy::too_many_arguments, reason = "all of it is the head's look")]
    fn head(
        &self,
        key: &SharedString,
        card: &MemoryCard,
        is_open: bool,
        turned: f32,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let arrow = icon(Icon::ChevronRight, 13.0).turned(90.0 * turned);
        let arrow = div().flex_none().child(arrow);
        let arrow = if is_open {
            arrow.text_color(palette.dim())
        } else {
            arrow
                .opacity(0.55)
                .text_color(palette.ghost())
                .group_hover(key.clone(), |arrow| {
                    arrow.opacity(1.0).text_color(palette.dim())
                })
        };
        let tag = card.tag.clone().map(|tag| {
            let (color, wash) = tone(card.tone, palette);
            let tag = div()
                .id("tag")
                .flex()
                .flex_none()
                .items_center()
                .h(px(18.0))
                .px(px(7.0))
                .rounded(px(6.0))
                .bg(wash)
                .text_size(px(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(color)
                .child(label(tag).spacing(0.01));
            if card.kind == MemoryKind::Note {
                titled(tag, "Saved by another session on this project")
            } else {
                tag
            }
        });
        let title = div()
            .flex()
            .items_center()
            .min_w_0()
            .gap(px(7.0))
            .text_size(px(13.5))
            .line_height(px(18.0))
            .text_color(palette.fg(0.92))
            .child(
                div()
                    .min_w_0()
                    .child(label(card.title.clone()).spacing(-0.008).cut()),
            )
            .children(tag);
        let peek = card.peek.clone().filter(|_| !is_open);
        let has_peek = peek.is_some();
        let peek = peek.map(|peek| {
            let line = peek.split_whitespace().collect::<Vec<_>>().join(" ");
            div().flex_1().min_w_0().child(label(line).cut())
        });
        let about = div()
            .min_w_0()
            .when(has_peek, Styled::flex_none)
            .text_color(palette.ghost())
            .child(label(card.about.clone()).tabular().cut());
        let texts = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .gap(px(2.0))
            .child(title)
            .child(
                div()
                    .flex()
                    .items_center()
                    .min_w_0()
                    .gap(px(8.0))
                    .text_size(px(12.5))
                    .line_height(px(16.0))
                    .text_color(palette.dim())
                    .children(peek)
                    .child(about),
            );
        let turns = card.key.clone();
        let head = pressable("head", card.title.clone())
            .aria_expanded(is_open)
            .w_full()
            .gap(px(8.0))
            .min_h(px(52.0))
            .py(px(9.0))
            .pl(px(8.0))
            .pr(px(10.0))
            .rounded(px(11.0))
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .child(arrow)
            .child(texts)
            .on_click(cx.listener(move |this, _, _, cx| {
                if this.editors.contains_key(&turns) {
                    return;
                }
                if !this.opened.remove(&turns) {
                    this.opened.insert(turns.clone());
                }
                cx.notify();
            }));
        ringed(head, "head ring", 11.0, window, cx)
    }

    fn actions(
        &self,
        card: &MemoryCard,
        is_editing: bool,
        asks: bool,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let act = |name: &'static str| {
            pressable(name, name)
                .flex_none()
                .justify_center()
                .gap(px(5.0))
                .h(px(26.0))
                .min_w(px(26.0))
                .px(px(6.0))
                .rounded(px(7.0))
                .text_size(px(11.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(palette.dim())
                .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
        };
        let lit = |act: gpui::StyleRefinement| act.bg(palette.fg(0.09)).text_color(palette.high());
        let edit = card.can_edit.then(|| {
            let card = card.clone();
            let edit = act("Edit")
                .hover(lit)
                .child(icon(Icon::Pencil, 12.5))
                .on_click(cx.listener(move |this, _, window, cx| {
                    if is_editing {
                        return;
                    }
                    if card.kind != MemoryKind::Note {
                        this.opened.insert(card.key.clone());
                    }
                    this.write(&card.key, card.kind, &card.title, &card.text, window, cx);
                }));
            titled(edit, "Edit")
        });
        let delete = card.can_delete.then(|| {
            let card = card.clone();
            let color: Hsla = gpui::rgb(0x00e5_735f).into();
            let delete = act("Delete")
                .map(|delete| {
                    if asks {
                        delete.bg(color.opacity(0.14)).text_color(color)
                    } else {
                        delete.hover(lit)
                    }
                })
                .child(icon(Icon::Trash2, 13.0))
                .children(asks.then(|| label("Delete")))
                .on_click(cx.listener(move |this, _, _, cx| this.delete(&card, cx)));
            let says = if asks {
                "Click again to delete"
            } else {
                "Delete"
            };
            titled(delete, says)
        });
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(2.0))
            .pr(px(10.0))
            .children(edit)
            .children(delete)
    }

    fn section(
        &mut self,
        section: &MemorySection,
        nth: &mut usize,
        ink: &Ink,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let palette = ink.palette;
        let mut cards = Vec::with_capacity(section.cards.len());
        for card in &section.cards {
            cards.push(self.card(*nth, card, ink, window, cx));
            *nth += 1;
        }
        let hint = section.hint.clone().map(|hint| {
            let shown = div()
                .id(SharedString::from(section.title.clone()))
                .px(px(4.0))
                .pb(px(8.0))
                .text_size(px(11.5))
                .line_height(relative(1.5))
                .text_color(palette.ghost())
                .child(label(hint.clone()).cut());
            titled(shown, hint)
        });
        div()
            .flex()
            .flex_col()
            .w_full()
            .mt(px(10.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .pt(px(6.0))
                    .px(px(4.0))
                    .pb(px(2.0))
                    .text_size(px(12.5))
                    .line_height(relative(1.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(palette.dim())
                    .child(label(section.title.clone()))
                    .child(
                        div()
                            .text_color(palette.ghost())
                            .child(label(section.cards.len().to_string()).tabular()),
                    ),
            )
            .children(hint)
            .child(div().flex().flex_col().gap(px(6.0)).children(cards))
    }

    fn list(
        &mut self,
        look: &MemoriesLook,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let ink = Ink::new(
            palette,
            mono(cx),
            self.selecting.texts.clone(),
            self.kept.clone(),
            self.state.clone(),
            self.session.as_str().into(),
            self.width - 2.0 * BESIDE - BEFORE - AFTER,
        )
        .measured(Measure::PLAIN);
        let list = div()
            .flex()
            .flex_col()
            .w_full()
            .gap(px(4.0))
            .pt(px(4.0))
            .px(px(BESIDE))
            .pb(px(18.0));
        let search = look.can_search.then(|| self.search(palette, window, cx));
        let trouble = look.trouble.clone().map(|why| {
            let color: Hsla = gpui::rgb(palette.pick(0xe5735f, 0xc4432b)).into();
            div()
                .mt(px(8.0))
                .mb(px(2.0))
                .px(px(11.0))
                .py(px(8.0))
                .rounded(px(9.0))
                .bg(Hsla::from(gpui::rgb(0x00e5_735f)).opacity(0.08))
                .text_size(px(12.5))
                .line_height(relative(1.5))
                .text_color(color)
                .child(paragraph(why))
        });
        let writes = self.editors.get(NEW);
        let writes = writes.map(|editor| self.editor(NEW, editor, palette, cx));
        let list = list.children(search).children(trouble).children(writes);
        let mut nth = 0;
        let mut sections = Vec::with_capacity(look.sections.len());
        for section in &look.sections {
            sections.push(self.section(section, &mut nth, &ink, window, cx));
        }
        let no_match = look
            .no_match
            .clone()
            .map(|says| note(palette).child(label(says)));
        list.children(sections).children(no_match)
    }

    fn search(&self, palette: Palette, window: &Window, cx: &mut Context<Self>) -> Div {
        let focus = self.search.read(cx).focus_handle(cx);
        let has_keyboard = focus.is_focused(window);
        let is_empty = self.search.read(cx).value().is_empty();
        let clear = (!is_empty).then(|| {
            pressable("Clear", "Clear")
                .flex_none()
                .p(px(2.0))
                .rounded(px(4.0))
                .text_color(palette.dim())
                .child(icon(Icon::X, 12.0))
                .on_click(cx.listener(|this, _, window, cx| {
                    cx.stop_propagation();
                    this.search
                        .update(cx, |search, cx| search.set_value("", window, cx));
                    cx.notify();
                }))
        });
        let edge = has_keyboard.then(|| {
            div()
                .absolute()
                .inset_0()
                .rounded(px(8.0))
                .border_1()
                .border_color(palette.fg(0.22))
        });
        div().pt(px(8.0)).pb(px(2.0)).child(
            div()
                .id("search")
                .relative()
                .flex()
                .items_center()
                .gap(px(7.0))
                .h(px(30.0))
                .px(px(9.0))
                .rounded(px(8.0))
                .bg(palette.fg(0.06))
                .cursor_text()
                .text_size(px(13.0))
                .text_color(palette.dim())
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                // Here it is for nothing in the chat beside.
                .capture_action(|_: &Escape, _, cx| cx.stop_propagation())
                .on_click(move |_, window, cx| focus.focus(window, cx))
                .children(edge)
                .child(icon(Icon::Search, 13.0))
                .child(div().flex_1().min_w_0().child(hinted(
                    &self.search,
                    palette.dim(),
                    palette,
                    cx,
                )))
                .children(clear),
        )
    }
}

impl Editor {
    fn can_save(&self, cx: &App) -> bool {
        let text = self.text.read(cx).text(cx);
        let title = self.title.as_ref().map(|title| title.read(cx).value());
        let is_written = match title {
            Some(title) => !title.trim().is_empty() && !text.trim().is_empty(),
            None => text != self.before,
        };
        is_written && !self.is_saving
    }
}

/// A line in the middle of the view.
fn note(palette: Palette) -> Div {
    div()
        .flex()
        .items_center()
        .justify_center()
        .gap(px(8.0))
        .py(px(24.0))
        .text_size(px(12.5))
        .text_color(palette.dim())
}

fn box_of_file(palette: Palette) -> Div {
    div()
        .px(px(11.0))
        .py(px(9.0))
        .rounded(px(9.0))
        .bg(palette.fg(0.04))
        .border_1()
        .border_color(hsla(palette.theme.color.border.subtle))
        .text_color(palette.high())
}

/// The field of an editor.
fn look_of(kind: MemoryKind) -> Look {
    match kind {
        MemoryKind::Note => Look {
            frame: |palette, _| {
                div()
                    .p(px(4.0))
                    .text_size(px(13.0))
                    .line_height(px(20.0))
                    .text_color(palette.high())
            },
            hint: Some(TEXT_HINT),
            lines: 4,
            line: 20.0,
            least: 64.0,
        },
        MemoryKind::Own => Look {
            frame: |palette, _| {
                box_of_file(palette)
                    .text_size(px(13.0))
                    .line_height(px(20.0))
            },
            hint: None,
            lines: 10,
            line: 20.0,
            least: 54.0,
        },
        MemoryKind::Instructions => Look {
            frame: |palette, cx| {
                box_of_file(palette)
                    .font_family(mono(cx))
                    .text_size(px(12.0))
                    .line_height(px(19.0))
            },
            hint: None,
            lines: 16,
            line: 19.0,
            least: 54.0,
        },
    }
}

/// The colour of a word beside a name, and of what is behind it.
fn tone(tone: MemoryTone, palette: Palette) -> (Hsla, Hsla) {
    let of = |dark, light, wash| {
        let color = gpui::rgb(palette.pick(dark, light)).into();
        (color, Hsla::from(gpui::rgb(wash)).opacity(0.12))
    };
    match tone {
        MemoryTone::Plain => (palette.dim(), palette.fg(0.07)),
        MemoryTone::Amber => of(0xe0b367, 0x9a6a12, 0x00e0_b367),
        MemoryTone::Blue => of(0x8fb3ff, 0x2f62c8, 0x006e_a0ff),
        MemoryTone::Green => of(0x73c991, 0x2f8a52, 0x0073_c991),
    }
}

/// All that a card has to read.
fn shown(
    card: &MemoryCard,
    scroll: &SmoothScroll,
    ink: &Ink,
    window: &mut Window,
    cx: &mut App,
) -> Div {
    let palette = ink.palette;
    let text = if card.kind == MemoryKind::Note {
        let text = ink.plain(card.text.clone(), palette.med());
        div()
            .text_size(px(13.0))
            .line_height(relative(1.6))
            .child(text.within(px(ink.width)))
            .into_any_element()
    } else {
        let text = if card.text.is_empty() {
            "_Empty_"
        } else {
            &card.text
        };
        let text = markdown(&text.to_owned().into(), ink, window, cx);
        let (page, more, above) = scroll.place();
        div()
            .relative()
            .group("text")
            .child(
                scroll
                    .area("text", window, cx)
                    .max_h(px(HIGHEST))
                    .child(whole(vec![text], 0.0, palette.scale)),
            )
            .children(thumb("text", page, more, above, palette))
            .into_any_element()
    };
    let under = card.under.clone().map(|under| {
        div()
            .font_family(ink.mono.clone())
            .text_size(px(11.0))
            .line_height(relative(1.5))
            .text_color(palette.ghost())
            .child(label(under).cut())
    });
    div()
        .flex()
        .flex_col()
        .w_full()
        .gap(px(10.0))
        .child(text)
        .children(under)
}

fn since_epoch() -> i64 {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    now.map_or(0, |now| now.as_millis() as i64)
}

impl Render for MemoriesView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.selecting.texts.begin();
        let palette = palette(window, cx);
        let measured = measured(cx.weak_entity(), |this: &mut Self| &mut this.width);
        let page = div().relative().size_full().child(measured);
        if self.memories.is_none() {
            let text = "Open a session to see what its agent remembers.";
            return page.child(empty(Icon::Layers, "No session", text, palette));
        }
        let query = self.search.read(cx).value();
        let look = self.now.look(&query, since_epoch());
        if !look.is_read {
            let loads = note(palette)
                .child(spinner(12.0, 1.7, palette.dim()))
                .child(label("Loading…"));
            return page.child(loads);
        }
        if look.is_empty && !self.editors.contains_key(NEW) && look.trouble.is_none() {
            let add = small_button("New memory", "New memory", false, palette)
                .on_click(cx.listener(|this, _, window, cx| this.write_new(window, cx)));
            let nothing = empty(Icon::Layers, NOTHING, NOTHING_TEXT, palette);
            return page.child(nothing.child(div().mt(px(8.0)).child(add)));
        }
        if self.width <= 0.0 {
            return page;
        }
        let list = self.list(&look, palette, window, cx);
        let area = self.scroll.area("memories", window, cx).child(list);
        let area = self
            .scroll
            .with_thumb("memories", area, palette)
            .size_full();
        let area = self
            .selecting
            .in_area(area, |this: &mut Self| &mut this.selecting, cx);
        page.child(area)
    }
}
