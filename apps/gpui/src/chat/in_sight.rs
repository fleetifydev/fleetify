//! The blocks of a text that are out of sight: they take their room without
//! being made. A page that scrolls is made anew in each frame, and of a long
//! answer only a part shows.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use fleetify_content::markdown::{Content, Kind};
use gpui::{
    canvas, div, prelude::*, px, size, AnyElement, App, AvailableSpace, Bounds, Pixels, Window,
};

use crate::chat::ink::{Flow, Ink, Measure};
use crate::ui::scroll::Sideways;
use crate::ui::strut;

/// How far out of the page a block is still made. One that comes into sight from
/// further away in a single frame is made late, in [`waiting`].
const NEAR: Pixels = px(80.0);

/// How the parts of a text that scroll sideways are scrolled, by their places.
pub type Wides = Rc<RefCell<HashMap<u64, Sideways>>>;

/// What the blocks of one text were like when they were last made.
pub struct Blocks {
    content: Rc<Content>,
    /// The blocks that footnotes lead to ([`Content::notes`]).
    notes: Vec<(usize, String)>,
    set: Set,
    seen: RefCell<HashMap<usize, Seen>>,
    wides: Wides,
}

/// What the height of a block depends on, beside its text.
#[derive(Clone, PartialEq)]
struct Set {
    width: f32,
    scale: f32,
    zoom: f32,
    measure: Measure,
    mono: gpui::SharedString,
}

#[derive(Clone, Copy)]
struct Seen {
    /// The space it wants above and below it.
    around: (f32, f32),
    /// How many places its parts have ([`Ink::key`]).
    keys: u64,
    /// To parts of a pixel, once it was drawn.
    height: Option<f32>,
    /// Where it was in the last frame that had it.
    place: Option<Bounds<Pixels>>,
}

impl Blocks {
    /// For `content`, which may be `before` with more to it: an answer grows at
    /// its end.
    pub fn of(content: &Rc<Content>, ink: &Ink, before: Option<&Rc<Self>>) -> Rc<Self> {
        let set = Set {
            width: ink.width,
            scale: ink.palette.scale,
            zoom: ink.zoom(),
            measure: ink.measure,
            mono: ink.mono.clone(),
        };
        let is_text = |before: &&Rc<Self>| Rc::ptr_eq(&before.content, content);
        if let Some(before) = before.filter(is_text).filter(|before| before.set == set) {
            return before.clone();
        }
        let mut seen = HashMap::new();
        let mut wides = Wides::default();
        if let Some(before) = before {
            let known = before.seen.borrow();
            for (nth, (at, _)) in content.blocks().enumerate() {
                // What comes after a change may be in another place.
                if part(content, at) != part(&before.content, at) {
                    break;
                }
                if nth == 0 {
                    wides = before.wides.clone();
                }
                if let Some(one) = known.get(&at).filter(|_| before.set == set) {
                    seen.insert(at, *one);
                }
            }
        }
        Rc::new(Self {
            content: content.clone(),
            notes: content.notes(),
            set,
            seen: RefCell::new(seen),
            wides,
        })
    }

    pub fn notes(&self) -> &[(usize, String)] {
        &self.notes
    }

    pub fn wides(&self) -> Wides {
        self.wides.clone()
    }

    /// Whether the block `at` can be left out. An image and a diagram only take
    /// their room when they are there, and a footnote is looked for by where it is
    /// drawn.
    fn can_wait(&self, at: usize) -> bool {
        let nodes = part(&self.content, at);
        let has_note = |note: &(usize, String)| (at..at + nodes.len()).contains(&note.0);
        !self.notes.iter().any(has_note)
            && !nodes.iter().any(|node| {
                matches!(
                    node.kind,
                    Kind::Image { .. } | Kind::CodeBlock { diagram: true, .. }
                )
            })
    }

    /// The block `at`, made by `make`, unless it is out of sight.
    pub fn block(
        self: &Rc<Self>,
        at: usize,
        ink: &Ink,
        window: &mut Window,
        cx: &mut App,
        make: impl Fn(&Ink, &mut Window, &mut App) -> Option<Flow> + 'static,
    ) -> Option<Flow> {
        let first = ink.place();
        let known = self.seen.borrow().get(&at).copied();
        if let Some(Seen {
            around: (top, bottom),
            keys,
            height: Some(height),
            place: Some(place),
        }) = known
        {
            let (top_of_page, end) = ink
                .page
                .unwrap_or_else(|| (px(0.0), window.viewport_size().height));
            let is_away = place.bottom() < top_of_page - NEAR || place.top() > end + NEAR;
            // One with no height leaves nothing out, and `strut` can't be that low.
            if is_away && height > 0.0 {
                let (counted, ink) = (ink, ink.clone_at(first));
                let make = move |window: &mut Window, cx: &mut App| {
                    make(&ink, window, cx).map(|flow| flow.body)
                };
                let body = waiting(self.clone(), at, height, make);
                // What comes after it has the same places either way.
                counted.skip(keys);
                return Some(Flow::new(top, bottom, body));
            }
        }
        let flow = make(ink, window, cx)?;
        if !self.can_wait(at) {
            return Some(flow);
        }
        let mut seen = self.seen.borrow_mut();
        let one = seen.entry(at).or_insert(Seen {
            around: (flow.top, flow.bottom),
            keys: 0,
            height: None,
            place: None,
        });
        (one.around, one.keys) = ((flow.top, flow.bottom), ink.place() - first);
        let has_height = one.height.is_some();
        let body = drawn(self.clone(), at, has_height, flow.body);
        Some(Flow::new(flow.top, flow.bottom, body))
    }

    fn saw(&self, at: usize, see: impl FnOnce(&mut Seen)) {
        if let Some(one) = self.seen.borrow_mut().get_mut(&at) {
            see(one);
        }
    }
}

/// The block `at`, with what is inside it.
fn part(content: &Content, at: usize) -> &[fleetify_content::markdown::ContentNode] {
    let nodes = content.nodes.get(at..).unwrap_or_default();
    let inside = nodes.first().map_or(0, |node| node.inside + 1);
    &nodes[..inside.min(nodes.len())]
}

/// A block that is made, which notes where it is and how high.
fn drawn(blocks: Rc<Blocks>, at: usize, has_height: bool, body: AnyElement) -> impl IntoElement {
    /// GPUI tells a box in whole pixels. This one is as many times as wide as the
    /// block is high, so its width tells the parts of a pixel too.
    const TIMES: f32 = 1024.0;
    let ruler = (!has_height).then(|| {
        let blocks = blocks.clone();
        let note = move |bounds: Bounds<Pixels>, _: &mut Window, _: &mut App| {
            blocks.saw(at, |one| {
                one.height = Some(f32::from(bounds.size.width) / TIMES);
            });
        };
        let ruler = canvas(note, |_, (), _, _| ())
            .absolute()
            .top_0()
            .bottom_0()
            .left_0()
            .aspect_ratio(TIMES);
        div().absolute().inset_0().overflow_hidden().child(ruler)
    });
    let note = move |bounds: Bounds<Pixels>, _: &mut Window, _: &mut App| {
        blocks.saw(at, |one| one.place = Some(bounds));
    };
    div()
        .relative()
        .flex()
        .flex_col()
        .w_full()
        .child(body)
        .child(canvas(note, |_, (), _, _| ()).absolute().inset_0())
        .children(ruler)
}

/// The room of a block that is out of sight. It is made after all if it turns out
/// to be in sight: the page may have gone further than it does in a frame.
fn waiting(
    blocks: Rc<Blocks>,
    at: usize,
    height: f32,
    make: impl FnOnce(&mut Window, &mut App) -> Option<AnyElement> + 'static,
) -> impl IntoElement {
    let scale = blocks.set.scale;
    let block = canvas(
        move |bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App| {
            blocks.saw(at, |one| one.place = Some(bounds));
            if !bounds.intersects(&window.content_mask().bounds) {
                return None;
            }
            let mut body = make(window, cx)?;
            let room = size(
                AvailableSpace::Definite(bounds.size.width),
                AvailableSpace::MinContent,
            );
            body.prepaint_as_root(bounds.origin, room, window, cx);
            Some(body)
        },
        |_, body: Option<AnyElement>, window, cx| {
            if let Some(mut body) = body {
                body.paint(window, cx);
            }
        },
    );
    div()
        .relative()
        .flex()
        .flex_none()
        .w_full()
        .child(strut(height, scale))
        .child(block.absolute().inset_0())
}
