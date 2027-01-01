//! What the parts of a message are drawn with, and the small parts they share.

use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher as _};
use std::panic::Location;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use fleetify_content::links::ImagePolicy;
use fleetify_content::markdown::Content;
use fleetify_tokens::motion::easing;
use fleetify_tokens::typography::chat::{clean, focused, reading};
use fleetify_tokens::CubicBezier;
use fleetify_viewmodel::chat::turns::{self, Reads};
use gpui::{
    canvas, div, prelude::*, px, size, AnyElement, App, AvailableSpace, Bounds, ClipboardItem,
    ContentMask, Div, Element, ElementId, Entity, EntityId, GlobalElementId, Hsla, Image,
    InspectorElementId, LayoutId, MouseButton, Pixels, SharedString, Stateful, Style, Window,
};
use gpui_base::motion::transition;
use tokio::runtime::Handle;

use crate::assets::Icon;
use crate::chat::agent_login::AgentLogin;
use crate::chat::cards::CodeField;
use crate::chat::code::Colored;
use crate::chat::in_sight::{Blocks, Wides};
use crate::state::AppState;
use crate::theme::{curve, hsla, Palette};
use crate::ui::button::{fading, Fades};
use crate::ui::icon::icon;
use crate::ui::motion::over;
use crate::ui::picture::{fetch, picture_at, Fetched};
use crate::ui::rich::{rich, Look, Rich};
use crate::ui::scroll::SmoothScroll;
use crate::ui::selection::{TextKey, Texts};
use crate::ui::strut;

/// `cubic-bezier(.32,.72,0,1)`, along which the chat's parts come and go.
pub const GLIDE: CubicBezier = easing::GLIDE;

/// What is open in a transcript, and its texts, read once.
#[derive(Default)]
pub struct Kept {
    open: RefCell<HashSet<SharedString>>,
    /// When what came in while the chat shows did.
    arrived: RefCell<HashMap<SharedString, Instant>>,
    read: RefCell<HashMap<TextKey, (SharedString, Rc<Content>)>>,
    /// The blocks of those, as they were last drawn.
    blocks: RefCell<HashMap<(Named, u64), Rc<Blocks>>>,
    pictures: RefCell<HashMap<u64, Pictured>>,
    /// The pictures of the web that the user had loaded, by their addresses.
    fetched: RefCell<HashMap<String, Fetched>>,
    /// The fields for the codes of sign-ins, by the address of each.
    codes: RefCell<HashMap<String, Rc<CodeField>>>,
    /// The cards that sign an agent in, by the message of each.
    logins: RefCell<HashMap<String, Entity<AgentLogin>>>,
    /// The colours of code.
    pub(super) colored: RefCell<HashMap<TextKey, Colored>>,
    /// What was opened last, to bring it into view.
    revealed: RefCell<Option<Revealed>>,
}

/// Something that was just opened.
#[derive(Clone)]
pub struct Revealed {
    what: SharedString,
    pub since: Instant,
    /// Where it was drawn last.
    pub bounds: Option<Bounds<Pixels>>,
    /// The page goes there, up or down, not only until all of it shows.
    pub is_goal: bool,
}

impl Kept {
    /// Opens or closes `what`, and has what opens brought into view.
    pub fn reveal(&self, what: SharedString) {
        self.turn(what.clone());
        let revealed = self.is_open(&what).then(|| Revealed {
            what,
            since: Instant::now(),
            bounds: None,
            is_goal: false,
        });
        *self.revealed.borrow_mut() = revealed;
    }

    /// Has the page go to `what`.
    pub fn go_to(&self, what: SharedString) {
        *self.revealed.borrow_mut() = Some(Revealed {
            what,
            since: Instant::now(),
            bounds: None,
            is_goal: true,
        });
    }

    /// What is to be brought into view, if it is still.
    pub fn revealed(&self) -> Option<Revealed> {
        self.revealed.borrow().clone()
    }

    /// Forgets where that was drawn: it counts once, until it is drawn again.
    pub fn take_bounds(&self) -> Option<Bounds<Pixels>> {
        self.revealed.borrow_mut().as_mut()?.bounds.take()
    }

    pub fn stop_revealing(&self) {
        *self.revealed.borrow_mut() = None;
    }

    /// Notes where `what` is, when it is to be brought into view.
    pub fn watch(self: &Rc<Self>, what: &SharedString) -> Option<impl IntoElement> {
        let is_it = matches!(&*self.revealed.borrow(), Some(one) if one.what == *what);
        let kept = self.clone();
        is_it.then(|| {
            let note = move |bounds: Bounds<Pixels>, _: &mut Window, _: &mut App| {
                if let Some(revealed) = &mut *kept.revealed.borrow_mut() {
                    revealed.bounds = Some(bounds);
                }
            };
            canvas(note, |_, (), _, _| ()).absolute().inset_0()
        })
    }

    pub fn is_open(&self, what: &str) -> bool {
        self.open.borrow().contains(what)
    }

    pub fn turn(&self, what: SharedString) {
        let mut open = self.open.borrow_mut();
        if !open.remove(&what) {
            open.insert(what);
        }
    }

    /// Has something glide in.
    pub fn arrives(&self, what: impl Into<SharedString>) {
        let mut arrived = self.arrived.borrow_mut();
        arrived.entry(what.into()).or_insert_with(Instant::now);
    }

    /// Has something glide in again when it comes back.
    pub fn left(&self, what: &str) {
        self.arrived.borrow_mut().remove(what);
    }

    /// `text` as a tree. It is read once for as long as it stands at `key`.
    fn read(&self, key: TextKey, text: &SharedString) -> Rc<Content> {
        let mut read = self.read.borrow_mut();
        if let Some((had, content)) = read.get(&key) {
            if had == text {
                return content.clone();
            }
        }
        let content = Rc::new(Content::parse(text, ImagePolicy::default()));
        read.insert(key, (text.clone(), content.clone()));
        content
    }

    /// The image in a `data:` URL.
    pub fn picture(&self, url: &str) -> Option<Arc<Image>> {
        match self.picture_of(url, || Some(url.into())) {
            Pictured::As(image) => Some(image),
            Pictured::Not | Pictured::Unreadable => None,
        }
    }

    /// The image that `key` names, in the `data:` URL that `url` makes. That is
    /// asked once: such a URL is as long as its image.
    pub fn picture_of<'a>(
        &self,
        key: impl Hash,
        url: impl FnOnce() -> Option<Cow<'a, str>>,
    ) -> Pictured {
        let mut hasher = DefaultHasher::new();
        key.hash(&mut hasher);
        let mut pictures = self.pictures.borrow_mut();
        let picture = pictures
            .entry(hasher.finish())
            .or_insert_with(|| match url() {
                Some(url) => picture_at(&url).map_or(Pictured::Unreadable, Pictured::As),
                None => Pictured::Not,
            });
        picture.clone()
    }

    /// The picture at `address` on the web, once the user had it loaded.
    pub fn fetched(&self, address: &str) -> Option<Fetched> {
        self.fetched.borrow().get(address).cloned()
    }

    /// Loads it, and has `view` drawn again once it is here.
    pub fn fetch(self: &Rc<Self>, address: String, runtime: &Handle, view: EntityId, cx: &mut App) {
        let is_known = self.fetched(&address).is_some();
        if is_known {
            return;
        }
        let mut fetched = self.fetched.borrow_mut();
        fetched.insert(address.clone(), Fetched::Underway);
        let asked = runtime.spawn(fetch(address.clone()));
        let kept = Rc::downgrade(self);
        cx.spawn(async move |cx| {
            let picture = asked.await.unwrap_or(Fetched::Missing);
            // The chat may be gone by now.
            if let Some(kept) = kept.upgrade() {
                kept.fetched.borrow_mut().insert(address, picture);
                cx.update(|cx| cx.notify(view));
            }
        })
        .detach();
        cx.notify(view);
    }

    /// Frees the images. GPUI keeps what it decoded until it is told.
    pub fn drop_pictures(&self, cx: &mut App) {
        for (_, picture) in self.pictures.borrow_mut().drain() {
            if let Pictured::As(image) = picture {
                image.remove_asset(cx);
            }
        }
        for (_, picture) in self.fetched.borrow_mut().drain() {
            if let Fetched::Here(image) = picture {
                image.remove_asset(cx);
            }
        }
    }

    /// The card that signs an agent in, in the message `message`. What is typed
    /// there stays while it is scrolled out of sight.
    pub fn login(
        &self,
        message: &str,
        make: impl FnOnce() -> Entity<AgentLogin>,
    ) -> Entity<AgentLogin> {
        let had = self.logins.borrow().get(message).cloned();
        had.unwrap_or_else(|| {
            let made = make();
            let mut logins = self.logins.borrow_mut();
            logins.insert(message.to_owned(), made.clone());
            made
        })
    }

    /// The field for the code of the sign-in at `url`.
    pub fn code(&self, url: &str, make: impl FnOnce() -> Rc<CodeField>) -> Rc<CodeField> {
        let had = self.codes.borrow().get(url).cloned();
        had.unwrap_or_else(|| {
            let made = make();
            self.codes.borrow_mut().insert(url.to_owned(), made.clone());
            made
        })
    }

    /// Forgets the read texts: what stands where has changed.
    pub fn moved(&self) {
        self.read.borrow_mut().clear();
    }
}

/// What became of something that may be an image.
#[derive(Clone)]
pub enum Pictured {
    Not,
    /// An image that this app can't show.
    Unreadable,
    As(Arc<Image>),
}

/// How large markdown is set (the React UI's `--md-*`).
#[derive(Clone, Copy, PartialEq)]
pub struct Measure {
    pub size: f32,
    pub leading: f32,
    /// What is under a paragraph.
    pub gap: f32,
    pub headings: [f32; 3],
    /// How far under the top of its line Chromium draws a bullet.
    pub mark_top: f32,
    /// Whether the bullets are paler than the text.
    pub has_pale_marks: bool,
    /// The size of the user's own messages.
    pub own_size: f32,
    pub tone: Tone,
    pub is_serif: bool,
    /// It is a file's own page, whose headings are set in another way.
    pub is_page: bool,
}

/// The colour of what is written.
#[derive(Clone, Copy, PartialEq)]
pub enum Tone {
    /// All of the text's own, or so much of it.
    High(f32),
    Med,
}

impl Measure {
    const CHAT: Self = Self {
        size: clean::SIZE,
        leading: clean::LEADING,
        gap: clean::GAP,
        headings: [clean::H1, clean::H2, clean::H3],
        mark_top: 11.0,
        has_pale_marks: true,
        own_size: clean::OWN_SIZE,
        tone: Tone::High(1.0),
        is_serif: false,
        is_page: false,
    };
    /// A file's own page.
    pub const PAGE: Self = Self {
        size: 13.5,
        leading: 1.65,
        gap: 10.0,
        headings: [19.0, 15.0, 13.5],
        mark_top: 9.0,
        has_pale_marks: false,
        tone: Tone::Med,
        is_page: true,
        ..Self::CHAT
    };
    /// Text that was made elsewhere, without a chat around it.
    pub const PLAIN: Self = Self {
        size: 14.0,
        leading: 1.65,
        gap: 14.0,
        headings: [18.0, 15.5, 14.0],
        mark_top: 9.0,
        has_pale_marks: false,
        ..Self::CHAT
    };
    /// An answer beside a chat.
    pub const ASIDE: Self = Self {
        tone: Tone::High(0.9),
        ..Self::PLAIN
    };
    const READING: Self = Self {
        size: reading::SIZE,
        leading: reading::LEADING,
        gap: reading::GAP,
        headings: [reading::H1, reading::H2, reading::H3],
        mark_top: 12.0,
        own_size: reading::OWN_SIZE,
        tone: Tone::High(0.92),
        is_serif: true,
        ..Self::CHAT
    };
    const FOCUSED: Self = Self {
        has_pale_marks: false,
        ..Self::CHAT
    };
    /// What an agent wrote between its steps, in a turn that is folded.
    pub const SLIM: Self = Self {
        size: 13.5,
        leading: 1.6,
        gap: 8.0,
        mark_top: 8.5,
        tone: Tone::Med,
        ..Self::CHAT
    };

    fn of(style: turns::Style) -> Self {
        match style {
            turns::Style::Reading => Self::READING,
            turns::Style::Clean => Self::CHAT,
            turns::Style::Focused => Self::FOCUSED,
        }
    }
}

/// How wide a chat's messages and its composer are at most.
pub fn column(style: turns::Style) -> f32 {
    match style {
        turns::Style::Reading => reading::COLUMN,
        turns::Style::Clean => clean::COLUMN,
        turns::Style::Focused => focused::COLUMN,
    }
}

/// What an item is known by.
#[derive(Clone, PartialEq, Eq, Hash)]
enum Named {
    Name(SharedString),
    Place(usize),
}

/// What the parts of one item of a transcript are drawn with.
#[derive(Clone)]
pub struct Ink {
    pub palette: Palette,
    pub mono: SharedString,
    pub texts: Texts,
    pub kept: Rc<Kept>,
    pub state: Entity<AppState>,
    pub session: Arc<str>,
    pub item: usize,
    /// The same by its name, if it has one: it keeps that when its place changes.
    named: Named,
    /// When the item arrived, unless it is still being made.
    since: Option<Instant>,
    /// How wide what is drawn next may be.
    pub width: f32,
    next: Rc<Cell<u64>>,
    /// How many places a part has that isn't always there.
    room: u64,
    pub measure: Measure,
    /// How the user wants to read it.
    pub reads: Reads,
    /// How large markdown is, of its usual size.
    zoom: f32,
    /// How the wide parts of the text that is drawn are scrolled, if they are
    /// to stay so while they are out of sight.
    pub wides: Option<Wides>,
    /// Where the page is from its top to its end, in the window. None where that is
    /// not known: it is all of the window then.
    pub page: Option<(Pixels, Pixels)>,
}

impl Ink {
    pub fn new(
        palette: Palette,
        mono: SharedString,
        texts: Texts,
        kept: Rc<Kept>,
        state: Entity<AppState>,
        session: Arc<str>,
        width: f32,
    ) -> Self {
        Self {
            palette,
            mono,
            texts,
            kept,
            state,
            session,
            item: 0,
            named: Named::Place(0),
            since: None,
            width,
            next: Rc::default(),
            room: 1 << 40,
            measure: Measure::CHAT,
            reads: Reads::default(),
            zoom: 1.0,
            wides: None,
            page: None,
        }
    }

    /// As the user wants to read the chats.
    pub fn read_as(self, reads: Reads) -> Self {
        Self {
            measure: Measure::of(reads.style),
            reads,
            ..self
        }
    }

    /// The colour of the text.
    pub fn color(&self) -> Hsla {
        match self.measure.tone {
            Tone::High(part) => self.palette.high().opacity(part),
            Tone::Med => self.palette.med(),
        }
    }

    /// The same for markdown of another measure than a chat's.
    pub fn measured(self, measure: Measure) -> Self {
        Self { measure, ..self }
    }

    /// The same for markdown that is `zoom` as large as usual.
    pub fn zoomed(self, zoom: f32) -> Self {
        Self { zoom, ..self }
    }

    /// The same for a text whose wide parts are scrolled as `wides` says.
    pub fn with_wides(&self, wides: Wides) -> Self {
        Self {
            wides: Some(wides),
            ..self.clone()
        }
    }

    /// The same on a page that is there in the window, from its top to its end.
    pub fn on_page(self, page: Option<(Pixels, Pixels)>) -> Self {
        Self { page, ..self }
    }

    pub fn zoom(&self) -> f32 {
        self.zoom
    }

    /// A length of markdown.
    pub fn sized(&self, length: f32) -> f32 {
        length * self.zoom
    }

    /// The same for the item in the place `item`, which arrived under the name
    /// `arrived`.
    pub fn of_item(&self, item: usize, arrived: Option<&str>) -> Self {
        let since = arrived.and_then(|name| self.kept.arrived.borrow().get(name).copied());
        let named = arrived.map_or(Named::Place(item), |name| {
            Named::Name(name.to_owned().into())
        });
        Self {
            item,
            named,
            since,
            next: Rc::default(),
            ..self.clone()
        }
    }

    /// The same for a part that is `less` narrower.
    pub fn narrower(&self, less: f32) -> Self {
        Self {
            width: self.width - less,
            ..self.clone()
        }
    }

    /// The place of the next text or part in the item.
    pub fn key(&self) -> TextKey {
        let nth = self.next.get();
        self.next.set(nth + 1);
        (self.item, nth)
    }

    /// How many places the item has so far.
    pub fn place(&self) -> u64 {
        self.next.get()
    }

    /// Leaves out the places of a part that isn't made.
    pub fn skip(&self, places: u64) {
        self.next.set(self.next.get() + places);
    }

    /// The same, to make a part later: its first text has the place `first`.
    pub fn clone_at(&self, first: u64) -> Self {
        Self {
            next: Rc::new(Cell::new(first)),
            ..self.clone()
        }
    }

    /// Makes a part that isn't always there. What comes after it has the same
    /// place either way, so a selection stays on its text.
    pub fn at_times<T>(&self, make: impl FnOnce(&Self) -> T) -> T {
        let first = self.next.get();
        let made = make(&Self {
            room: (self.room >> 12).max(1),
            ..self.clone()
        });
        self.next.set(first + self.room);
        made
    }

    /// An ID that no other part of the item has.
    pub fn id(&self, what: &'static str) -> ElementId {
        (what, self.key().1).into()
    }

    pub fn read(&self, text: &SharedString) -> (Rc<Content>, Rc<Blocks>) {
        let key = self.key();
        let content = self.kept.read(key, text);
        let mut kept = self.kept.blocks.borrow_mut();
        let key = (self.named.clone(), key.1);
        let blocks = Blocks::of(&content, self, kept.get(&key));
        kept.insert(key, blocks.clone());
        (content, blocks)
    }

    /// Text that can be selected, on the page or, `boxed`, on a surface of its
    /// own.
    pub fn text(&self, parts: Vec<(SharedString, Look)>, boxed: bool) -> Rich {
        let selection = &self.palette.theme.color.selection;
        let wash = if boxed {
            selection.soft
        } else {
            selection.normal
        };
        rich(parts).selectable(&self.texts, self.key(), hsla(wash))
    }

    /// Text in one colour.
    pub fn plain(&self, text: impl Into<SharedString>, color: Hsla) -> Rich {
        let look = Look {
            color: Some(color),
            ..Look::default()
        };
        self.text(vec![(text.into(), look)], false)
    }

    /// `--c-brd`
    pub fn line(&self) -> Hsla {
        hsla(self.palette.theme.color.border.subtle)
    }

    /// `--sidebar-border`
    pub fn card_line(&self) -> Hsla {
        hsla(self.palette.theme.color.border.sidebar)
    }

    /// `--sidebar`
    pub fn card(&self) -> Hsla {
        hsla(self.palette.theme.color.surface.sidebar)
    }

    /// `--c-err`
    pub fn error(&self) -> Hsla {
        hsla(self.palette.theme.color.error.text)
    }

    /// How far something that arrived has come: from 0 to 1, over `duration`.
    pub fn arrival(&self, what: &str, duration: Duration, window: &Window, cx: &App) -> f32 {
        let since = self.kept.arrived.borrow().get(what).copied();
        let Some(since) = since.filter(|_| !cx.reduce_motion()) else {
            return 1.0;
        };
        let part = since.elapsed().as_secs_f32() / duration.as_secs_f32();
        if part >= 1.0 {
            return 1.0;
        }
        window.request_animation_frame();
        curve(GLIDE)(part)
    }

    /// The same for a part of the item: it came with it, or just now if the
    /// item is still being made.
    pub fn part_arrival(
        &self,
        what: &SharedString,
        duration: Duration,
        window: &Window,
        cx: &App,
    ) -> f32 {
        let since = self.since.unwrap_or_else(Instant::now);
        let mut arrived = self.kept.arrived.borrow_mut();
        arrived.entry(what.clone()).or_insert(since);
        drop(arrived);
        self.arrival(what, duration, window, cx)
    }

    /// Something to press in the transcript: it leaves alone what is selected
    /// and where the keyboard is.
    pub fn held(button: Stateful<Div>) -> Stateful<Div> {
        button.on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
    }

    /// A small button that copies `text` (`CopyIconOnly`).
    pub fn copy_button(
        &self,
        text: impl Into<SharedString>,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let look = CopyLook {
            hovered: self.palette.srf(),
            rest: self.palette.ghost(),
            under: self.palette.med(),
            radius: 4.0,
            stroke: 2.0,
            stays: Duration::from_millis(1600),
        };
        self.copy_button_as(look, text, window, cx)
    }

    pub fn copy_button_as(
        &self,
        look: CopyLook,
        text: impl Into<SharedString>,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let id = self.id("copy");
        let text = text.into();
        let high = self.palette.high();
        window.with_id(id.clone(), |window| {
            let copied = window.use_keyed_state("copied", cx, |_, _| false);
            let is_copied = *copied.read(cx);
            let fades = Fades {
                rest: if is_copied { high } else { look.rest },
                hovered: look.under,
                background: look.hovered,
                duration: Duration::from_millis(100),
            };
            let title = if is_copied { "Copied" } else { "Copy" };
            let (shown, stroke) = if is_copied {
                (Icon::Check, 2.0)
            } else {
                (Icon::Copy, look.stroke)
            };
            let button = Self::held(fading("button", title, &fades, window, cx))
                .size(px(22.0))
                .rounded(px(look.radius))
                .child(icon(shown, 12.0).stroke(stroke))
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    cx.write_to_clipboard(ClipboardItem::new_string(text.to_string()));
                    copied.update(cx, |copied, cx| {
                        *copied = true;
                        cx.notify();
                    });
                    let copied = copied.downgrade();
                    cx.spawn(async move |cx| {
                        cx.background_executor().timer(look.stays).await;
                        let _ = copied.update(cx, |copied, cx| {
                            *copied = false;
                            cx.notify();
                        });
                    })
                    .detach();
                });
            div().id(id).flex_none().child(button).into_any_element()
        })
    }

    /// A part with its own scrolling, at most `height` high.
    pub fn scrolled(
        &self,
        height: f32,
        content: impl IntoElement,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let id = self.id("scrolled");
        let scroll = window.use_keyed_state(id.clone(), cx, |_, _| SmoothScroll::default());
        let scroll = scroll.read(cx).clone();
        scroll
            .area(id, window, cx)
            .max_h(px(height))
            .child(div().w_full().child(content))
            .into_any_element()
    }
}

/// How a button that copies looks.
#[derive(Clone, Copy)]
pub struct CopyLook {
    /// Behind it, under the pointer.
    pub hovered: Hsla,
    pub rest: Hsla,
    pub under: Hsla,
    pub radius: f32,
    pub stroke: f32,
    /// How long it says that it copied.
    pub stays: Duration,
}

/// A block of a text, with the space it wants above and below.
pub struct Flow {
    pub top: f32,
    pub bottom: f32,
    pub body: AnyElement,
}

impl Flow {
    pub fn new(top: f32, bottom: f32, body: impl IntoElement) -> Self {
        Self {
            top,
            bottom,
            body: body.into_any_element(),
        }
    }
}

/// What two margins that meet come to, as CSS collapses them.
fn collapsed(one: f32, other: f32) -> f32 {
    one.max(other).max(0.0) + one.min(other).min(0.0)
}

/// Blocks below each other. The space above the first and below the last stays
/// outside, as it does in a box with no edge of its own.
pub fn stacked(flows: Vec<Flow>, scale: f32) -> Flow {
    let mut all = div().flex().flex_col().w_full();
    let mut top = 0.0;
    let mut last: Option<f32> = None;
    for flow in flows {
        match last {
            None => top = flow.top,
            Some(bottom) => all = all.children(gap(collapsed(bottom, flow.top), scale)),
        }
        all = all.child(flow.body);
        last = Some(flow.bottom);
    }
    Flow::new(top, last.unwrap_or(0.0), all)
}

/// Blocks with the space above and below them, which is at least `below` at
/// the end.
pub fn whole(flows: Vec<Flow>, below: f32, scale: f32) -> AnyElement {
    let flow = stacked(flows, scale);
    div()
        .flex()
        .flex_col()
        .w_full()
        .children(gap(flow.top, scale))
        .child(flow.body)
        .children(gap(collapsed(flow.bottom, below), scale))
        .into_any_element()
}

fn gap(height: f32, scale: f32) -> Option<impl IntoElement> {
    (height > 0.0).then(|| strut(height, scale))
}

/// How a part folds away.
#[derive(Clone, Copy)]
pub struct Folding {
    pub height: Duration,
    pub along: CubicBezier,
    /// How long it takes to fade, when it does.
    pub fade: Option<Duration>,
}

/// A part that is there while it is open, or still folds away. It is made only
/// then, over the width that `ink` has.
pub fn folded(
    id: impl Into<ElementId>,
    open: bool,
    folding: Folding,
    ink: &Ink,
    window: &mut Window,
    cx: &mut App,
    content: impl FnOnce(&Ink, &mut Window, &mut App) -> AnyElement,
) -> Option<AnyElement> {
    window.with_id(id.into(), |window| {
        let target = if open { 1.0 } else { 0.0 };
        let along = over(folding.height, folding.along);
        let height = transition("height", target, along, window, cx);
        let opacity = match folding.fade {
            Some(fade) => transition("fade", target, over(fade, easing::EASE), window, cx),
            None => 1.0,
        };
        let is_there = open || height > 0.0;
        let content = ink.at_times(|ink| is_there.then(|| content(ink, window, cx)))?;
        if height >= 1.0 && opacity >= 1.0 {
            return Some(content);
        }
        let content = div().w_full().opacity(opacity).child(content);
        let reveal = Reveal {
            part: height,
            width: px(ink.width),
            content: content.into_any_element(),
        };
        Some(reveal.into_any_element())
    })
}

/// The upper part of something, as high as it has been opened.
struct Reveal {
    part: f32,
    width: Pixels,
    content: AnyElement,
}

impl Element for Reveal {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let room = size(
            AvailableSpace::Definite(self.width),
            AvailableSpace::MinContent,
        );
        let whole = self.content.layout_as_root(room, window, cx);
        let mut style = Style {
            flex_shrink: 0.0,
            ..Style::default()
        };
        style.size.width = self.width.into();
        style.size.height = (whole.height * self.part).into();
        (window.request_layout(style, None, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            self.content.prepaint_at(bounds.origin, window, cx);
        });
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (): &mut (),
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            self.content.paint(window, cx);
        });
    }
}
