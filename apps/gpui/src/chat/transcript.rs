//! The messages of a chat, one below the other, and how they scroll.

use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use fleetify_content::directives::strip_streaming;
use fleetify_tokens::typography::chat::clean;
use fleetify_tokens::typography::size as sizes;
use fleetify_viewmodel::chat::turns::{self, Item, Reads};
use fleetify_viewmodel::chat::{
    outline, reading, ChatTranscriptVm, CompactionState, Message, Subagent, Transcript,
};
use fleetify_viewmodel::mentions::Mentions;
use fleetify_viewmodel::observe::{Observable, Shown};
use gpui::{
    actions, div, linear_color_stop, linear_gradient, list, prelude::*, px, relative, AnyElement,
    App, ClipboardItem, Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight,
    KeyBinding, ListAlignment, ListOffset, ListState, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, Pixels, ScrollEvent, SharedString, Task, Window,
};

use crate::assets::mono;
use crate::chat::ink::{column, Ink, Kept};
use crate::chat::menu;
use crate::chat::message::{live, message, progress};
use crate::chat::outline::{Ask, Outline};
use crate::chat::turn::turn;
use crate::overlays::Overlays;
use crate::state::AppState;
use crate::theme::{hsla, palette, Palette};
use crate::ui::button::pressable;
use crate::ui::scroll::{thumb, HeldThumb, THUMB};
use crate::ui::selection::Texts;
use crate::ui::text::label;

actions!(chat, [CopySelection]);

/// How many messages show at first, and how many more with each press.
const WINDOW: usize = 12;
const MORE: usize = 80;
/// The room above the messages: the header lies over it.
const ABOVE: f32 = 68.0;
/// The same where no header does.
const ABOVE_BARE: f32 = 24.0;
const BELOW: f32 = 8.0;
const BESIDE: f32 = 32.0;
/// How high the fade is that the messages end in.
const FADE: f32 = 16.0;
/// Farther than this from the end, new messages don't scroll.
const AWAY: Pixels = px(80.0);
/// Closer than this to the start, older messages are loaded.
const NEAR_START: Pixels = px(200.0);
/// How much of the way is made in a 60th of a second: of the wheel's, and of
/// what an answer grows by.
const WHEEL_RATE: f32 = 0.1;
const FOLLOW_RATE: f32 = 0.16;
/// The same of the way to a message of the outline.
const JUMP_RATE: f32 = 0.24;
const JUMPS_FOR: Duration = Duration::from_millis(1100);
/// How far under the page's top such a message comes: the header lies over it.
const UNDER_HEADER: f32 = 44.0;
/// A browser's 100 px for a notch of three lines.
const LINE: f32 = 100.0 / 3.0;
const REVEALS_FOR: Duration = Duration::from_millis(650);

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([KeyBinding::new("ctrl-c", CopySelection, Some("Transcript"))]);
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Row {
    /// The room above, and the button that shows earlier messages.
    Top,
    /// A message, by its ID.
    Message(SharedString),
    /// An agent's turn, its work folded.
    Turn(SharedString),
    /// The answer that is being written.
    Live,
    /// What else goes on.
    Progress,
    Bottom,
}

/// Text to go on with in the composer.
pub struct Compose(pub String);

pub struct TranscriptView {
    state: Entity<AppState>,
    session: Arc<str>,
    chat: ChatTranscriptVm,
    shown: Shown<Transcript>,
    /// The messages to show, made of `source`.
    messages: Vec<Arc<Message>>,
    /// What shows of them as the user reads it, each with the place of its first
    /// message.
    items: Vec<(usize, Item)>,
    /// Those are to be made anew.
    is_stale: bool,
    reads: Reads,
    source: Arc<Vec<Arc<Message>>>,
    /// How many of them show.
    window: usize,
    rows: Vec<Row>,
    list: ListState,
    /// Where it is in the window, from its top to its end, once it was drawn.
    page: Option<(Pixels, Pixels)>,
    kept: Rc<Kept>,
    texts: Texts,
    typing: Typing,
    mentions: Rc<Mentions>,
    /// Whether the user scrolled away from the end.
    is_away: bool,
    /// What is left to scroll of the wheel's way.
    wheel: Pixels,
    /// How far to scroll up once the rows that went in above are laid out,
    /// and after how many frames they are.
    lift: Option<(u8, Pixels)>,
    /// How many more frames to look whether there is something to scroll.
    settling: u8,
    drawn: Instant,
    /// The bar, while the pointer has it.
    held: HeldThumb,
    width: f32,
    /// Whether a header lies over its start.
    has_header: bool,
    /// It is beside a chat, which has the outline then.
    is_beside: bool,
    /// The agent whose run it shows, in place of the chat.
    run: Option<Run>,
    /// What the user said, to go back to.
    outline: Outline,
    /// The message that it goes to, or the start.
    jump: Option<Jump>,
    selecting: Option<gpui::Point<Pixels>>,
    /// Draws the seconds of a compaction as they pass.
    ticks: Option<Task<()>>,
    focus: FocusHandle,
    _follows: Task<()>,
}

/// Draws what is over an agent's run, or under it.
pub type Around = fn(&Subagent, bool, Palette) -> AnyElement;

/// What an agent does that the chat's own started.
struct Run {
    id: String,
    shown: Option<Arc<Subagent>>,
    /// What it did, as a chat.
    log: Transcript,
    around: Around,
}

impl Run {
    fn around(&self, is_under: bool, palette: Palette) -> AnyElement {
        match &self.shown {
            Some(agent) => (self.around)(agent, is_under, palette),
            None => div().into_any_element(),
        }
    }
}

/// The last text of an answer shows letter by letter.
#[derive(Default)]
struct Typing {
    all: String,
    shown: usize,
}

impl Typing {
    fn set(&mut self, text: String) {
        let start = |text: &str| -> String { text.chars().take(16).collect() };
        let goes_on = text.len() >= self.shown
            && text.is_char_boundary(self.shown)
            && start(&text) == start(&self.all[..self.shown.min(self.all.len())])
            || self.shown == 0;
        if !goes_on {
            self.shown = text.len();
        }
        self.all = text;
    }

    fn is_done(&self) -> bool {
        self.shown >= self.all.len()
    }

    /// Shows what is typed in `passed` seconds.
    fn go_on(&mut self, passed: f32) {
        let rest = self.all[self.shown..].chars().count();
        let a_frame = rest.div_ceil(10).clamp(6, 64) as f32;
        let count = (a_frame * passed * 60.0).round().max(1.0) as usize;
        let next = self.all[self.shown..].char_indices().nth(count);
        self.shown = next.map_or(self.all.len(), |(at, _)| self.shown + at);
    }

    fn text(&self) -> &str {
        &self.all[..self.shown]
    }
}

impl EventEmitter<Compose> for TranscriptView {}

/// The way to a message of the outline.
struct Jump {
    /// The start without one.
    to: Option<SharedString>,
    /// How many frames until what shows anew is laid out.
    waits: u8,
    since: Instant,
}

impl Focusable for TranscriptView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl TranscriptView {
    pub fn new(
        state: Entity<AppState>,
        session: &str,
        chat: ChatTranscriptVm,
        cx: &mut Context<Self>,
    ) -> Self {
        let follows = follow(chat.transcript().clone(), cx);
        cx.observe(&state, |this, state, cx| {
            this.read_as(state.read(cx).reads(), cx);
            let mentions = Mentions::new(state.read(cx).names());
            if *this.mentions != mentions {
                this.mentions = Rc::new(mentions);
                cx.notify();
            }
        })
        .detach();
        cx.on_release(|this, cx| this.kept.drop_pictures(cx))
            .detach();
        let mentions = Mentions::new(state.read(cx).names());
        let reads = state.read(cx).reads();
        let rows = vec![Row::Top, Row::Bottom];
        let list = ListState::new(rows.len(), ListAlignment::Top, px(800.0)).measure_all();
        Self {
            state,
            session: session.into(),
            chat,
            shown: Shown::default(),
            messages: Vec::new(),
            items: Vec::new(),
            is_stale: false,
            reads,
            source: Arc::default(),
            window: WINDOW,
            rows,
            list,
            page: None,
            kept: Rc::default(),
            texts: Texts::default(),
            typing: Typing::default(),
            mentions: Rc::new(mentions),
            is_away: false,
            wheel: px(0.0),
            lift: None,
            settling: 0,
            drawn: Instant::now(),
            held: HeldThumb::default(),
            width: 0.0,
            has_header: true,
            is_beside: false,
            run: None,
            outline: Outline::default(),
            jump: None,
            selecting: None,
            ticks: None,
            focus: cx.focus_handle(),
            _follows: follows,
        }
    }

    pub fn overlays(&self, cx: &App) -> Entity<Overlays> {
        self.state.read(cx).overlays.clone()
    }

    pub fn transcript(&self) -> &Transcript {
        match &self.run {
            Some(run) => &run.log,
            None => &self.shown.snapshot,
        }
    }

    /// Beside a chat, without a header over its start.
    pub fn beside(mut self) -> Self {
        self.has_header = false;
        self.is_beside = true;
        self
    }

    /// Shows what the agent `id` does that the chat's own started, in place of
    /// the chat. `around` draws what is over and under it.
    pub fn of_run(mut self, id: &str, around: Around) -> Self {
        self.run = Some(Run {
            id: id.to_owned(),
            shown: None,
            log: Transcript::default(),
            around,
        });
        self.beside()
    }

    /// Takes over what the agent did since. Whether that is anything.
    fn read_run(&mut self) -> bool {
        let Some(run) = &mut self.run else {
            return true;
        };
        let agents = &self.shown.snapshot.subagents;
        let now = agents.iter().find(|agent| agent.id == run.id);
        let is_same = match (now, &run.shown) {
            (Some(now), Some(before)) => Arc::ptr_eq(now, before),
            (now, before) => now.is_none() && before.is_none(),
        };
        if !is_same {
            run.log = now.map(|now| now.transcript()).unwrap_or_default();
            run.shown = now.cloned();
            // What is under it may be another.
            let last = self.rows.len() - 1;
            self.list.remeasure_items(last..last + 1);
        }
        !is_same
    }

    /// Tells how wide the page is.
    pub fn set_width(&mut self, width: f32, cx: &mut Context<Self>) {
        if self.width != width {
            self.width = width;
            self.list.remeasure();
            cx.notify();
        }
    }

    /// Without a header over their start, the messages end in a fade there too.
    pub fn set_header(&mut self, has_header: bool, cx: &mut Context<Self>) {
        if self.has_header != has_header {
            self.has_header = has_header;
            self.list.remeasure_items(0..1);
            cx.notify();
        }
    }

    /// Goes to the end and stays there.
    pub fn go_to_end(&mut self, cx: &mut Context<Self>) {
        self.is_away = false;
        (self.wheel, self.jump) = (px(0.0), None);
        self.lift = None;
        self.list.scroll_to_end();
        self.settling = 2;
        cx.notify();
    }

    /// Keeps the end in sight now that the page is higher or lower.
    pub fn room_changed(&mut self, cx: &mut Context<Self>) {
        self.settling = 2;
        if !self.is_working() && !self.is_away {
            self.list.scroll_to_end();
        }
        cx.notify();
    }

    fn is_working(&self) -> bool {
        self.transcript().turn.running
    }

    /// Takes over what the transcript became.
    fn changed(&mut self, was_working: bool, cx: &mut Context<Self>) {
        if !self.read_run() {
            return;
        }
        let now = self.transcript().clone();
        let before = std::mem::replace(&mut self.source, now.messages.clone());
        let is_new = !Arc::ptr_eq(&before, &now.messages);
        if is_new {
            let first = self.messages.get(self.start()).map(|one| one.id.clone());
            let messages = reading::shown(&now.messages);
            let had = std::mem::replace(&mut self.messages, messages);
            if self.is_away {
                // What the user reads doesn't make room for what is new.
                let first = self
                    .messages
                    .iter()
                    .position(|one| Some(&one.id) == first.as_ref());
                let shown = first.map_or(0, |at| self.messages.len() - at);
                self.window = self.window.max(shown);
            }
            self.keep_places(&had);
            self.is_stale = true;
            let asks = self.messages.iter().filter_map(|message| {
                outline::ask(message).map(|text| Ask {
                    id: message.id.clone().into(),
                    text: text.into(),
                })
            });
            self.outline.asks = asks.collect();
        }
        let last = now.answer.iter().rev().find_map(|block| block.text());
        self.typing
            .set(last.map(strip_streaming).unwrap_or_default());
        if self.is_away {
            self.keep_place(Self::lay_out);
        } else {
            self.lay_out();
        }
        if self.is_working() || was_working {
            self.settling = 2;
        }
        // An answer that grows is followed smoothly, but a new message is not:
        // the rows it puts in place of others would all go by.
        if !self.is_away && (is_new || !self.is_working()) {
            self.list.scroll_to_end();
        }
        cx.notify();
    }

    /// Forgets what was kept by a message's place when the places changed.
    fn keep_places(&mut self, had: &[Arc<Message>]) {
        let same = had
            .iter()
            .zip(&self.messages)
            .take_while(|(one, other)| one.id == other.id)
            .count();
        if same < had.len() {
            self.kept.moved();
            self.texts.clear();
        }
    }

    /// Takes over how the user wants to read the chats.
    fn read_as(&mut self, reads: Reads, cx: &mut Context<Self>) {
        if self.reads == reads {
            return;
        }
        self.reads = reads;
        self.is_stale = true;
        self.texts.clear();
        if self.is_away {
            self.keep_place(Self::lay_out);
        } else {
            self.lay_out();
        }
        self.list.remeasure();
        self.settling = 2;
        if !self.is_away {
            self.list.scroll_to_end();
        }
        cx.notify();
    }

    /// The first message that shows.
    fn start(&self) -> usize {
        self.messages.len().saturating_sub(self.window)
    }

    /// Makes the items anew where they may have changed: not with every part of an
    /// answer that is written. Gives those before.
    fn read_items(&mut self) -> Option<Vec<(usize, Item)>> {
        std::mem::take(&mut self.is_stale).then(|| {
            let start = self.start();
            let items = turns::items(&self.messages[start..], self.reads);
            let items = items.into_iter().map(|(at, item)| (start + at, item));
            std::mem::replace(&mut self.items, items.collect())
        })
    }

    /// Makes the rows anew, and tells the list which ones changed.
    fn lay_out(&mut self) {
        let had = self.read_items();
        let now = self.transcript();
        let is_compacting = now
            .compaction
            .as_ref()
            .is_some_and(|compaction| compaction.state == CompactionState::Running);
        let has_answer = !now.answer.is_empty() || !now.calls.is_empty();
        let mut rows = vec![Row::Top];
        rows.extend(self.items.iter().map(|(_, item)| match item {
            Item::Message(message) => Row::Message(message.id.clone().into()),
            Item::Turn(turn) => Row::Turn(turn.id.to_string().into()),
        }));
        if self.is_working() && has_answer && !is_compacting {
            rows.push(Row::Live);
        }
        if is_compacting || now.container.is_some() {
            rows.push(Row::Progress);
        }
        rows.push(Row::Bottom);
        let (range, count) = difference(&self.rows, &rows);
        for row in &rows[range.start..range.start + count] {
            match row {
                Row::Message(id) => self.kept.arrives(id.clone()),
                Row::Live => {
                    self.kept.left("live");
                    self.kept.arrives("live");
                }
                Row::Turn(_) | Row::Top | Row::Progress | Row::Bottom => {}
            }
        }
        if !range.is_empty() || count > 0 {
            self.list.splice(range.clone(), count);
        }
        // A row that stays may show something else, and be higher or lower.
        let before = (1..range.start).map(|at| (at, at));
        let ends = range.start + count;
        let after = (range.end..self.rows.len()).zip(ends..);
        for (was, now) in before.chain(after).filter(|_| had.is_some()) {
            let had = had.as_deref().unwrap_or_default();
            let was = was.checked_sub(1).and_then(|at| had.get(at));
            let shown = self.items.get(now - 1);
            if was.zip(shown).is_some_and(|(was, now)| was.1 != now.1) {
                self.list.remeasure_items(now..now + 1);
            }
        }
        self.rows = rows;
    }

    fn show_earlier(&mut self, cx: &mut Context<Self>) {
        self.keep_place(|this| {
            this.window += MORE;
            this.is_stale = true;
            this.lay_out();
        });
        cx.notify();
    }

    pub(super) fn outline(&mut self) -> &mut Outline {
        &mut self.outline
    }

    /// Goes to the user's message `id`, or to the start of all.
    pub(super) fn jump(&mut self, id: Option<&str>, cx: &mut Context<Self>) {
        let at = id.map(|id| self.messages.iter().position(|message| message.id == id));
        let from = match at {
            None => 0,
            Some(Some(at)) => at,
            Some(None) => return,
        };
        self.kept.stop_revealing();
        self.wheel = px(0.0);
        if from < self.start() {
            self.keep_place(|this| {
                this.window = this.messages.len() - from;
                this.is_stale = true;
                this.lay_out();
            });
        }
        self.jump = Some(Jump {
            to: id.map(|id| id.to_owned().into()),
            waits: 2,
            since: Instant::now(),
        });
        cx.notify();
    }

    /// How far it is to the row with the message `id`, or to the start.
    fn way_to(&self, id: Option<&SharedString>) -> Pixels {
        let Some(id) = id else { return -self.above() };
        let row = Row::Message(id.clone());
        let Some(item_ix) = self.rows.iter().position(|one| *one == row) else {
            return px(0.0);
        };
        // The list tells where a row is only by going there.
        let (top, before) = (self.list.logical_scroll_top(), self.above());
        self.list.scroll_to(ListOffset {
            item_ix,
            offset_in_item: px(0.0),
        });
        let way = self.above() - before;
        self.list.scroll_to(top);
        way - px(UNDER_HEADER)
    }

    /// The place of the last of the user's messages that is passed.
    fn passed(&self) -> usize {
        let top = self.list.logical_scroll_top().item_ix;
        let edge = self.list.viewport_bounds().top() + px(outline::PASSED);
        let is_passed = |ask: &Ask| {
            let row = self
                .rows
                .iter()
                .position(|row| matches!(row, Row::Message(id) if *id == ask.id));
            // One that doesn't show is above all that does.
            row.is_none_or(|ix| {
                let below = || self.list.bounds_for_item(ix);
                ix < top || below().is_some_and(|bounds| bounds.top() <= edge)
            })
        };
        let asks = &self.outline.asks;
        asks.iter().rposition(is_passed).unwrap_or_default()
    }

    /// Changes the rows while what is on screen stays where it is.
    fn keep_place(&mut self, change: impl FnOnce(&mut Self)) {
        let top = self.list.logical_scroll_top();
        let had = self.rows.clone();
        // Earlier messages go in below the first row: the one after it is what
        // stays.
        let first = self.list.bounds_for_item(1).filter(|_| top.item_ix == 0);
        let above = first.map(|first| first.top() - self.list.viewport_bounds().top());
        change(self);
        if let Some(above) = above {
            let now = self.rows.iter().position(|row| *row == had[1]);
            if let Some(item_ix) = now.filter(|ix| *ix > 1) {
                self.list.scroll_to(ListOffset {
                    item_ix,
                    offset_in_item: px(0.0),
                });
                self.lift = Some((1, above));
            }
            return;
        }
        let now = had.get(top.item_ix).and_then(|row| {
            let same = self.rows.iter().position(|one| one == row);
            same.or_else(|| match row {
                // What was being written is a message now. The card of an
                // error may have come after it.
                Row::Live => self.rows.iter().position(|one| {
                    matches!(one, Row::Message(_) | Row::Turn(_)) && !had.contains(one)
                }),
                // A message gets another ID when it is stored.
                Row::Message(_) | Row::Turn(_) => {
                    (self.rows.len() + top.item_ix).checked_sub(had.len())
                }
                Row::Top | Row::Progress | Row::Bottom => None,
            })
        });
        if let Some(item_ix) = now.filter(|ix| *ix != 0) {
            self.list.scroll_to(ListOffset {
                item_ix,
                offset_in_item: top.offset_in_item,
            });
        }
    }

    /// How far the end is below what shows, as of the last frame.
    fn below(&self) -> Pixels {
        let (most, now) = (
            self.list.max_offset_for_scrollbar().y,
            self.list.scroll_px_offset_for_scrollbar().y,
        );
        (most + now).max(px(0.0))
    }

    fn above(&self) -> Pixels {
        -self.list.scroll_px_offset_for_scrollbar().y
    }

    /// The user has the bar where this much of the page is `above`.
    fn hold_at(&mut self, above: Pixels, cx: &mut Context<Self>) {
        if !self.list.is_scrollbar_dragging() {
            self.list.scrollbar_drag_started();
        }
        self.kept.stop_revealing();
        (self.jump, self.wheel) = (None, px(0.0));
        let is_up = above < self.above();
        self.list
            .set_offset_from_scrollbar(gpui::point(px(0.0), -above));
        self.is_away = self.below() > AWAY;
        if is_up && above < NEAR_START {
            self.load_older();
        }
        cx.notify();
    }

    fn on_wheel(&mut self, event: &ScrollEvent, cx: &mut Context<Self>) {
        let way = event.delta.pixel_delta(px(LINE)).y;
        if way == px(0.0) {
            return;
        }
        self.kept.stop_revealing();
        self.jump = None;
        cx.stop_propagation();
        // Down is positive from here on.
        let to = (self.wheel - way).clamp(-self.above(), self.below());
        if self.wheel == px(0.0) {
            self.drawn = Instant::now();
        }
        self.wheel = to;
        cx.notify();
    }

    /// Scrolls on, and types on. Asks for another frame while there is more.
    fn go_on(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let passed = self.drawn.elapsed().as_secs_f32().clamp(0.001, 0.1);
        self.drawn = Instant::now();
        let still = cx.reduce_motion();
        let part = |rate: f32| {
            if still {
                1.0
            } else {
                1.0 - (1.0 - rate).powf(passed * 60.0)
            }
        };
        let mut goes_on = false;
        if let Some((frames, up)) = self.lift.take() {
            if let Some(frames) = frames.checked_sub(1) {
                self.lift = Some((frames, up));
                goes_on = true;
            } else {
                self.list.scroll_by(-up);
            }
        }
        if !self.typing.is_done() {
            self.typing.go_on(if still { 100.0 } else { passed });
            self.settling = 2;
            goes_on = true;
        }
        if let Some(mut jump) = self.jump.take() {
            // Asked anew in each frame: what comes into sight may turn out to be
            // higher than it was taken for.
            let way = self.way_to(jump.to.as_ref());
            let way = way.clamp(-self.above(), self.below());
            let is_near = way.abs() < px(1.0) || jump.since.elapsed() > JUMPS_FOR;
            if jump.waits > 0 {
                jump.waits -= 1;
                self.jump = Some(jump);
            } else if is_near {
                self.scroll_by(way);
            } else {
                self.scroll_by(way * part(JUMP_RATE));
                self.jump = Some(jump);
            }
            goes_on = true;
        } else if self.wheel != px(0.0) {
            let step = if self.wheel.abs() < px(0.5) {
                self.wheel
            } else {
                self.wheel * part(WHEEL_RATE)
            };
            self.wheel -= step;
            self.scroll_by(step);
            goes_on = true;
        } else if let Some(step) = self.reveal(part(0.2)) {
            if self.kept.revealed().is_some_and(|one| one.is_goal) {
                self.scroll_by(step);
            } else {
                self.list.scroll_by(step);
            }
            goes_on = true;
        } else if self.is_working() && !self.is_away && !self.held.is_on() {
            let rest = self.below();
            if rest > px(0.0) {
                let step = if rest < px(8.0) {
                    rest
                } else {
                    rest * part(FOLLOW_RATE)
                };
                self.list.scroll_by(step);
                goes_on = true;
            }
        }
        if self.settling > 0 {
            self.settling -= 1;
            goes_on = true;
        }
        if let Some(at) = self.selecting {
            goes_on |= self.scroll_to_select(at);
        }
        if goes_on {
            window.request_animation_frame();
        }
    }

    /// Scrolls as the user has it.
    fn scroll_by(&mut self, step: Pixels) {
        self.list.scroll_by(step);
        self.is_away = self.below() - step > AWAY;
        if step < px(0.0) && self.above() + step < NEAR_START {
            self.load_older();
        }
    }

    /// Has the messages before those that are here come, if there are any.
    fn load_older(&self) {
        let history = &self.transcript().history;
        if history.loaded && history.older && !history.loading_older {
            self.chat.load_older();
        }
    }

    /// How far to scroll to bring what was just opened into view.
    fn reveal(&self, part: f32) -> Option<Pixels> {
        let revealed = self.kept.revealed()?;
        if revealed.since.elapsed() > REVEALS_FOR {
            self.kept.stop_revealing();
            return None;
        }
        let page = self.list.viewport_bounds();
        let bounds = if revealed.is_goal {
            self.kept.take_bounds()
        } else {
            revealed.bounds
        };
        let step = bounds.map_or(px(0.0), |bounds| {
            let below = bounds.bottom() - (page.bottom() - px(28.0));
            let room = bounds.top() - (page.top() + px(84.0));
            if revealed.is_goal {
                return room.clamp(-self.above(), self.below().max(px(0.0)));
            }
            below.min(room).max(px(0.0))
        });
        Some(step * part)
    }

    /// Scrolls while text is selected past the page's edge.
    fn scroll_to_select(&mut self, at: gpui::Point<Pixels>) -> bool {
        let page = self.list.viewport_bounds();
        let past = if at.y < page.top() {
            at.y - page.top()
        } else if at.y > page.bottom() {
            at.y - page.bottom()
        } else {
            return false;
        };
        self.scroll_by((past * 0.2).clamp(px(-24.0), px(24.0)));
        self.texts.drag(at);
        true
    }

    fn column(&self) -> f32 {
        (self.width - THUMB).min(column(self.reads.style) + 2.0 * BESIDE) - 2.0 * BESIDE
    }

    fn ink(&self, window: &Window, cx: &App) -> Ink {
        Ink::new(
            palette(window, cx),
            mono(cx),
            self.texts.clone(),
            self.kept.clone(),
            self.state.clone(),
            self.session.clone(),
            self.column(),
        )
        .read_as(self.reads)
        .on_page(self.page)
    }

    fn row(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(row) = self.rows.get(ix).cloned() else {
            return div().into_any_element();
        };
        let ink = self.ink(window, cx);
        let content = match &row {
            Row::Top => {
                let over = self.run.as_ref().map(|run| run.around(false, ink.palette));
                let top = self.top(ink.palette, cx);
                Some(div().child(top).children(over).into_any_element())
            }
            Row::Message(id) | Row::Turn(id) => {
                let shown = self.items.get(ix - 1).cloned();
                shown.and_then(|(at, shown)| {
                    let (transcript, mentions) = (self.transcript().clone(), self.mentions.clone());
                    let ink = ink.of_item(at, Some(&**id));
                    window.with_id(id.clone(), |window| match shown {
                        Item::Message(shown) => {
                            message(&shown, &transcript, &mentions, &ink, window, cx)
                        }
                        Item::Turn(shown) => Some(turn(&shown, &transcript, &ink, window, cx)),
                    })
                })
            }
            Row::Live => {
                let ink = ink.of_item(self.messages.len(), None);
                let transcript = self.transcript().clone();
                let typed = self.typing.text().to_owned();
                Some(window.with_id("live", |window| live(&transcript, &typed, &ink, window, cx)))
            }
            Row::Progress => Some(self.progress(&ink, cx)),
            Row::Bottom => Some(match &self.run {
                Some(run) => run.around(true, ink.palette),
                None => div().h(px(BELOW)).into_any_element(),
            }),
        };
        div()
            .id(("row", ix))
            .w_full()
            .flex()
            .justify_center()
            .on_scroll(cx.listener(|this, event, _, cx| this.on_wheel(event, cx)))
            .child(div().w(px(self.column())).flex_none().children(content))
            .into_any_element()
    }

    fn top(&self, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        let hidden = self.start();
        let more = (hidden > 0).then(|| {
            let (count, name) = (
                hidden.min(MORE),
                if hidden == 1 { "message" } else { "messages" },
            );
            let rest = if hidden > MORE {
                format!(" · {hidden} hidden")
            } else {
                String::new()
            };
            let says = format!("Show {count} earlier {name}{rest}");
            let button = Ink::held(pressable("earlier", says.clone()))
                .px(px(14.0))
                .py(px(6.0))
                .rounded(px(7.0))
                .border_1()
                .border_color(hsla(palette.theme.color.border.subtle))
                .bg(palette.fg(0.05))
                .text_size(px(sizes::S12))
                .font_weight(FontWeight::MEDIUM)
                .text_color(palette.med())
                .hover(|button| button.text_color(palette.high()).bg(palette.fg(0.09)))
                .child(label(says))
                .on_click(cx.listener(|this, _, _, cx| this.show_earlier(cx)));
            div()
                .mt(px(4.0))
                .mb(px(16.0))
                .flex()
                .justify_center()
                .child(button)
        });
        div()
            .pt(px(if self.has_header { ABOVE } else { ABOVE_BARE }))
            .flex()
            .flex_col()
            .children(more)
            .into_any_element()
    }

    /// What goes on below the messages: a container that starts, or a
    /// compaction.
    fn progress(&mut self, ink: &Ink, cx: &mut Context<Self>) -> AnyElement {
        let now = self.transcript().clone();
        let container = now.container.as_ref().map(|container| {
            let says = if container.detail.is_empty() {
                container.step.clone()
            } else {
                container.detail.clone()
            };
            div()
                .id("container")
                .child(progress(says, container.pct, None, ink, cx))
        });
        let compaction = now
            .compaction
            .as_ref()
            .filter(|compaction| compaction.state == CompactionState::Running)
            .map(|compaction| {
                let since = (since_epoch() - compaction.started_at).max(0) / 1000;
                self.ticks.get_or_insert_with(|| {
                    cx.spawn(async move |this, cx| {
                        cx.background_executor().timer(Duration::from_secs(1)).await;
                        let _ = this.update(cx, |this, cx| {
                            this.ticks = None;
                            cx.notify();
                        });
                    })
                });
                let after = (since >= 5).then(|| format!("{}s", since / 5 * 5));
                let says = "Compacting conversation…".to_owned();
                div()
                    .id("compaction")
                    .child(progress(says, None, after, ink, cx))
            });
        div()
            .children(container)
            .children(compaction)
            .into_any_element()
    }

    fn press(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if window.default_prevented() {
            return;
        }
        window.prevent_default();
        self.focus.focus(window, cx);
        self.texts.press(event.position, event.click_count);
        self.selecting = Some(event.position);
        cx.notify();
    }

    fn drag(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        if self.selecting.is_none() {
            return;
        }
        // The release was somewhere it wasn't heard.
        if event.pressed_button != Some(MouseButton::Left) {
            return self.release(cx);
        }
        self.selecting = Some(event.position);
        self.texts.drag(event.position);
        cx.notify();
    }

    fn release(&mut self, cx: &mut Context<Self>) {
        if self.selecting.take().is_some() {
            self.texts.release();
            cx.notify();
        }
    }

    fn copy(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = self.texts.selected() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }
}

impl Render for TranscriptView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.go_on(window, cx);
        self.texts.begin();
        // The list can't be asked while it makes its rows. It has no height before
        // it is drawn for the first time.
        let page = self.list.viewport_bounds();
        self.page = (page.size.height > px(0.0)).then(|| (page.top(), page.bottom()));
        let palette = palette(window, cx);
        let card = hsla(palette.theme.color.surface.card);
        // The messages end in a fade. It is only over them, so that the light in
        // the window's corner goes on beside it.
        let fade = |angle: f32| {
            div()
                .absolute()
                .left_0()
                .right(px(THUMB))
                .flex()
                .justify_center()
                .child(div().w(px(self.column())).h(px(FADE)).bg(linear_gradient(
                    angle,
                    linear_color_stop(card, 0.0),
                    linear_color_stop(card.opacity(0.0), 1.0),
                )))
        };
        let above = (!self.has_header).then(|| fade(180.0).top_0());
        let fade = fade(0.0).bottom_0();
        let messages = list(
            self.list.clone(),
            cx.processor(|this, ix, window, cx| this.row(ix, window, cx)),
        )
        .size_full()
        .pr(px(THUMB));
        let has_outline = !self.is_beside;
        let active = if has_outline { self.passed() } else { 0 };
        let outline = has_outline.then(|| self.outline.draw(active, palette, window, cx));
        let outline = outline.flatten();
        let page = self.list.viewport_bounds().size.height;
        let more = self.list.max_offset_for_scrollbar().y;
        if !self.held.is_on() && self.list.is_scrollbar_dragging() {
            self.list.scrollbar_drag_ended();
        }
        let view = cx.weak_entity();
        let thumb = thumb(
            "transcript",
            page,
            more,
            self.above(),
            &self.held,
            palette,
            move |above, _, cx| {
                let _ = view.update(cx, |this, cx| this.hold_at(above, cx));
            },
        );
        div()
            .id("transcript")
            .key_context("Transcript")
            .track_focus(&self.focus)
            .group("transcript")
            .relative()
            .size_full()
            .text_size(px(clean::SIZE))
            .line_height(relative(1.5))
            .on_action(cx.listener(|this, _: &CopySelection, _, cx| this.copy(cx)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event, window, cx| this.press(event, window, cx)),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    if let Some(text) = this.texts.selected() {
                        let overlays = this.overlays(cx);
                        menu::open(&cx.entity(), &overlays, text, event.position, window, cx);
                    }
                }),
            )
            .on_mouse_move(cx.listener(|this, event, _, cx| this.drag(event, cx)))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, cx| this.release(cx)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, cx| this.release(cx)),
            )
            .child(messages)
            .child(fade)
            .children(above)
            .children(outline)
            .children(thumb)
    }
}

/// What to replace in `before` to get `after`: a range, and how many are there
/// instead.
fn difference(before: &[Row], after: &[Row]) -> (Range<usize>, usize) {
    let same = |pairs: &mut dyn Iterator<Item = (&Row, &Row)>| {
        pairs.take_while(|(one, other)| one == other).count()
    };
    let start = same(&mut before.iter().zip(after));
    let end = same(
        &mut before[start..]
            .iter()
            .rev()
            .zip(after[start..].iter().rev()),
    );
    (start..before.len() - end, after.len() - end - start)
}

fn since_epoch() -> i64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    now.map_or(0, |now| now.as_millis() as i64)
}

/// Keeps the transcript as the core has it.
fn follow(observed: Observable<Transcript>, cx: &mut Context<TranscriptView>) -> Task<()> {
    cx.spawn(async move |this, cx| loop {
        let mut changes = observed.subscribe();
        loop {
            let Some(update) = changes.next().await else {
                return;
            };
            let kept = this.update(cx, |this, cx| {
                let was_working = this.is_working();
                let kept = this.shown.update(update);
                this.changed(was_working, cx);
                kept
            });
            match kept {
                Ok(Ok(())) => {}
                // An update was missed: a new subscription starts from the
                // whole.
                Ok(Err(_)) => break,
                Err(_) => return,
            }
        }
    })
}
