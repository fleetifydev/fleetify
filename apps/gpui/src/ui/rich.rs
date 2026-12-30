//! Text in several styles over as many lines as it needs, which can be
//! selected and copied, and may hold links and formulas.

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::Range;
use std::panic::Location;
use std::rc::Rc;

use fleetify_content::math::{self, Formula};
use gpui::{
    canvas, div, fill, point, prelude::*, px, size, App, AvailableSpace, Bounds, CursorStyle,
    Element, ElementId, FontStyle, FontWeight, GlobalElementId, GlyphId, Hitbox, HitboxBehavior,
    Hsla, InspectorElementId, LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    Pixels, Point, SharedString, StrikethroughStyle, Style, UnderlineStyle, Window,
};

use crate::ui::math::paint;
use crate::ui::selection::{Place, PlacedLine, TextKey, Texts};
use crate::ui::text::{ends_of, high, Set, Setting, ELLIPSIS, SLACK};

/// How a part of a text differs from the style around it.
#[derive(Clone, Default)]
pub struct Look {
    pub color: Option<Hsla>,
    pub weight: Option<FontWeight>,
    pub family: Option<SharedString>,
    /// Its size, of the text's.
    pub scale: Option<f32>,
    /// Its own `letter-spacing`, in ems.
    pub spacing: Option<f32>,
    pub italic: bool,
    pub underlined: bool,
    pub struck: bool,
    /// How far it is above the line, in ems of the text's size.
    pub raised: f32,
    /// The box around it.
    pub framed: Option<Frame>,
    /// Which of the text's links it is.
    pub link: Option<usize>,
    /// What it shows in place of its text, which is the formula's TeX.
    pub math: Option<Rc<Formula>>,
}

impl PartialEq for Look {
    /// A formula is the same if it is the very same one: comparing two takes
    /// longer than setting them.
    fn eq(&self, other: &Self) -> bool {
        let formula = |look: &Self| look.math.as_ref().map(Rc::as_ptr);
        self.color == other.color
            && self.weight == other.weight
            && self.family == other.family
            && self.scale == other.scale
            && self.spacing == other.spacing
            && self.italic == other.italic
            && self.underlined == other.underlined
            && self.struck == other.struck
            && self.raised == other.raised
            && self.framed == other.framed
            && self.link == other.link
            && formula(self) == formula(other)
    }
}

/// The box around a part of a line, as a browser draws one around an inline
/// element: it takes room beside the part, none above or below.
#[derive(Clone, Copy, PartialEq)]
pub struct Frame {
    pub background: Hsla,
    pub border: Option<Hsla>,
    pub radius: f32,
    pub beside: f32,
    pub above: f32,
}

impl Frame {
    fn side(&self) -> Pixels {
        px(self.beside + if self.border.is_some() { 1.0 } else { 0.0 })
    }
}

/// How a text goes on after a full line.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Wrap {
    /// After a word, or within one that is too long for a line of its own.
    Words,
    /// After any letter.
    Letters,
    /// Not at all.
    Never,
}

type Follow = Rc<dyn Fn(usize, &mut Window, &mut App)>;

pub struct Rich {
    parts: Vec<(SharedString, Look)>,
    spacing: f32,
    wrap: Wrap,
    within: Option<Pixels>,
    most: usize,
    selected: Option<(Texts, TextKey, Hsla)>,
    follow: Option<Follow>,
    is_underlined: bool,
    lowers: Option<Rc<Cell<Pixels>>>,
}

thread_local! {
    /// Where the mouse went down on a text with links, for the texts that can't
    /// be selected: a press that began beside a link doesn't follow it.
    static PRESSED: Cell<Option<Point<Pixels>>> = const { Cell::new(None) };
    static KEPT: RefCell<Kept> = RefCell::default();
}

/// The texts that were set last. A page that scrolls is drawn anew in each frame,
/// and most of its texts are those of the frame before.
#[derive(Default)]
struct Kept {
    now: HashMap<u64, KeptText>,
    /// Those that `now` had before it was full. One that is still drawn goes back
    /// there; the others go when `now` is full again.
    before: HashMap<u64, KeptText>,
    /// How many letters `now` has.
    letters: usize,
}

struct KeptText {
    parts: Vec<(SharedString, Look)>,
    base: Setting,
    letters: Rc<Letters>,
}

impl Kept {
    /// About 5 MB, several times what a large window shows.
    const MOST: usize = 100_000;

    fn get(
        &mut self,
        key: u64,
        parts: &[(SharedString, Look)],
        base: &Setting,
    ) -> Option<Rc<Letters>> {
        if let Some(text) = self.before.remove(&key) {
            self.put(key, text);
        }
        let text = self.now.get(&key)?;
        let is_same = text.base == *base && text.parts == parts;
        is_same.then(|| text.letters.clone())
    }

    fn put(&mut self, key: u64, text: KeptText) {
        if self.letters > Self::MOST {
            self.before = std::mem::take(&mut self.now);
            self.letters = 0;
        }
        // An empty text takes some room too.
        self.letters += text.letters.all.len() + 16;
        self.now.insert(key, text);
    }
}

/// Text made of `parts`. A line end in one starts a new line.
pub fn rich(parts: Vec<(SharedString, Look)>) -> Rich {
    Rich {
        parts,
        spacing: 0.0,
        wrap: Wrap::Words,
        within: None,
        most: usize::MAX,
        selected: None,
        follow: None,
        is_underlined: true,
        lowers: None,
    }
}

/// What stands beside the first line of a text ([`Rich::lowering`]), as far
/// down as a formula pushes that line. It goes after the text in the page.
pub fn lowered(by: Rc<Cell<Pixels>>, child: impl IntoElement) -> impl IntoElement {
    let child = div().relative().size_full().child(child);
    let mut child = child.into_any_element();
    canvas(
        move |bounds, window, cx| {
            let room = bounds.size.map(AvailableSpace::Definite);
            child.prepaint_as_root(bounds.origin + point(px(0.0), by.get()), room, window, cx);
            child
        },
        |_, mut child, window, cx| child.paint(window, cx),
    )
    .size_full()
}

impl Rich {
    /// Tells `by` how much lower a formula makes its first line.
    pub fn lowering(mut self, by: Option<Rc<Cell<Pixels>>>) -> Self {
        self.lowers = by;
        self
    }

    /// Sets the letters `ems` further apart.
    pub fn spacing(mut self, ems: f32) -> Self {
        self.spacing = ems;
        self
    }

    pub fn wrap(mut self, wrap: Wrap) -> Self {
        self.wrap = wrap;
        self
    }

    /// Says how wide it is going to be. Its height then keeps the parts of a
    /// pixel that lines of an uneven height add up to.
    pub fn within(mut self, width: Pixels) -> Self {
        self.within = Some(width);
        self
    }

    /// Shows so many lines, the last with "…" if there are more.
    pub fn most(mut self, lines: usize) -> Self {
        self.most = lines;
        self
    }

    /// Lets it be selected, with `wash` behind what is.
    pub fn selectable(mut self, texts: &Texts, key: TextKey, wash: Hsla) -> Self {
        self.selected = Some((texts.clone(), key, wash));
        self
    }

    /// What a click on one of its links does.
    pub fn on_link(mut self, follow: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        self.follow = Some(Rc::new(follow));
        self
    }

    /// Doesn't underline the link that the pointer is on.
    pub fn without_underlines(mut self) -> Self {
        self.is_underlined = false;
        self
    }

    /// How narrow and how wide it can be: as its longest word, and on lines
    /// that only end where it says so.
    pub fn widths(&self, window: &Window) -> (Pixels, Pixels) {
        let letters = self.set(window);
        let width = |wrap, room| letters.widest(&letters.break_lines(wrap, room));
        let mut known = letters.widths.borrow_mut();
        if let Some((_, widths)) = known.iter().find(|(wrap, _)| *wrap == self.wrap) {
            return *widths;
        }
        let widths = (width(self.wrap, px(0.0)), width(Wrap::Never, letters.width));
        known.push((self.wrap, widths));
        widths
    }

    /// Every letter in its place, as if it were all one line.
    fn set(&self, window: &Window) -> Rc<Letters> {
        let base = Setting::here(self.spacing, false, window);
        // The same text may stand on a page in several colours and sizes.
        let mut key = DefaultHasher::new();
        for (text, look) in &self.parts {
            (text, look.color, look.family.as_ref()).hash(&mut key);
        }
        (base.color(), f32::from(base.size).to_bits()).hash(&mut key);
        let key = key.finish();
        let kept = KEPT.with_borrow_mut(|kept| kept.get(key, &self.parts, &base));
        kept.unwrap_or_else(|| {
            let letters = Rc::new(self.set_anew(&base, window));
            let text = KeptText {
                parts: self.parts.clone(),
                base,
                letters: letters.clone(),
            };
            KEPT.with_borrow_mut(|kept| kept.put(key, text));
            letters
        })
    }

    fn set_anew(&self, base: &Setting, window: &Window) -> Letters {
        let mut letters = Letters {
            all: Vec::new(),
            fonts: Vec::new(),
            text: self.parts.iter().map(|(text, _)| &**text).collect(),
            flow: String::new(),
            width: px(0.0),
            line_height: base.line_height,
            baseline: base.baseline(&base.set("x", window)),
            ends: OnceCell::new(),
            broken: RefCell::default(),
            widths: RefCell::default(),
        };
        let mut offset = 0;
        for (nth, (text, look)) in self.parts.iter().enumerate() {
            let setting = base.with(look);
            let side = look.framed.map_or(px(0.0), |frame| frame.side());
            // An empty line has no height to go by.
            let probe = setting.set("x", window);
            letters.fonts.push(Font {
                size: setting.size,
                letters: setting.letters(),
                color: setting.color(),
                above: px(probe.above / window.scale_factor()),
                below: px(probe.below / window.scale_factor()),
            });
            let first = letters.all.len();
            letters.width += side;
            if let Some(formula) = &look.math {
                let em = setting.size * math::SCALE;
                for (nth_piece, piece) in formula.pieces.iter().enumerate() {
                    letters.all.push(Letter {
                        mark: Sign::Math(nth_piece),
                        part: nth,
                        start: letters.width,
                        index: offset + (piece.from as usize).min(text.len()),
                        flow: letters.flow.len(),
                        drop: px(0.0),
                    });
                    letters.width += em * piece.width;
                    letters.flow.push(OBJECT);
                }
                offset += text.len();
                continue;
            }
            for (nth_line, line) in text.split('\n').enumerate() {
                if nth_line > 0 {
                    letters.all.push(Letter {
                        mark: Sign::End,
                        part: nth,
                        start: letters.width,
                        index: offset - 1,
                        flow: letters.flow.len(),
                        drop: px(0.0),
                    });
                    letters.flow.push('\n');
                }
                let set = setting.set(line, window);
                letters.all.extend(set.glyphs.iter().map(|glyph| Letter {
                    mark: Sign::Glyph(glyph.font, glyph.id, glyph.emoji),
                    part: nth,
                    start: letters.width + glyph.at.x,
                    index: offset + glyph.index,
                    flow: letters.flow.len() + glyph.index,
                    drop: glyph.at.y - base.size * look.raised,
                }));
                letters.flow.push_str(line);
                letters.width += set.width;
                offset += line.len() + 1;
            }
            // The last line has no end of its own.
            offset -= 1;
            // The room beside a framed part belongs to its first letter.
            if let (Some(letter), true) = (letters.all.get_mut(first), side > px(0.0)) {
                letter.start -= side;
            }
            letters.width += side;
        }
        letters
    }
}

impl Setting {
    /// This text style with what `look` changes.
    fn with(&self, look: &Look) -> Self {
        let mut run = self.run.clone();
        if let Some(color) = look.color {
            run.color = color;
        }
        if let Some(weight) = look.weight {
            run.font.weight = weight;
        }
        if let Some(family) = &look.family {
            run.font.family = family.clone();
        }
        if look.italic {
            run.font.style = FontStyle::Italic;
        }
        let size = self.size * look.scale.unwrap_or(1.0);
        Self {
            run,
            size,
            spacing: look.spacing.map_or(self.spacing, |ems| size * ems),
            ..*self
        }
    }
}

/// The letters of a text.
pub struct Letters {
    all: Vec<Letter>,
    /// What each part is drawn with.
    fonts: Vec<Font>,
    text: String,
    /// The text as lines are broken in it: with a sign for each piece of a
    /// formula.
    flow: String,
    width: Pixels,
    line_height: Pixels,
    /// From the top of a line.
    baseline: Pixels,
    /// Where a line may end in `flow`.
    ends: OnceCell<Vec<usize>>,
    /// The lines it was last broken into, by what they were asked for with.
    broken: RefCell<Vec<Broken>>,
    /// How narrow and how wide it can be, by how it wraps.
    widths: RefCell<Vec<(Wrap, (Pixels, Pixels))>>,
}

struct Broken {
    wrap: Wrap,
    width: Pixels,
    lines: Vec<Range<usize>>,
}

struct Font {
    size: Pixels,
    /// The size its letters are drawn in, which is another while they grow.
    letters: Pixels,
    color: Hsla,
    /// How far its letters reach from the baseline.
    above: Pixels,
    below: Pixels,
}

/// What a browser breaks lines around as it does around a box in a line.
const OBJECT: char = '\u{fffc}';

/// What there is at a place of a text.
#[derive(Clone, Copy)]
enum Sign {
    /// A letter: its font, and whether it is an emoji.
    Glyph(gpui::FontId, GlyphId, bool),
    /// A piece of its part's formula.
    Math(usize),
    /// A line's end.
    End,
}

struct Letter {
    mark: Sign,
    part: usize,
    /// Where it starts, on one line with all the others.
    start: Pixels,
    /// Its first byte in the text.
    index: usize,
    /// The same in what lines are broken in.
    flow: usize,
    /// How far it is below the baseline.
    drop: Pixels,
}

impl Letters {
    fn end_of(&self, nth: usize) -> Pixels {
        self.all
            .get(nth + 1)
            .map_or(self.width, |letter| letter.start)
    }

    fn is_space(&self, nth: usize) -> bool {
        self.flow[self.all[nth].flow..].starts_with([' ', '\t'])
    }

    /// The letters of each line when they have `width`. A line of no width
    /// holds a word.
    fn lines(&self, wrap: Wrap, width: Pixels) -> Vec<Range<usize>> {
        /// A layout asks for a few widths in turn.
        const WIDTHS: usize = 4;
        let mut broken = self.broken.borrow_mut();
        let known = broken
            .iter()
            .find(|one| (one.wrap, one.width) == (wrap, width));
        if let Some(known) = known {
            return known.lines.clone();
        }
        let lines = self.break_lines(wrap, width);
        if broken.len() == WIDTHS {
            broken.remove(0);
        }
        broken.push(Broken {
            wrap,
            width,
            lines: lines.clone(),
        });
        lines
    }

    fn break_lines(&self, wrap: Wrap, width: Pixels) -> Vec<Range<usize>> {
        let ends: &[usize] = match wrap {
            Wrap::Words => self.ends.get_or_init(|| ends_of(&self.flow)),
            _ => &[],
        };
        let mut ends = ends.iter().copied().peekable();
        let mut lines = Vec::new();
        let mut start = 0;
        let mut after_word = 0;
        for (nth, letter) in self.all.iter().enumerate() {
            if matches!(letter.mark, Sign::End) {
                lines.push(start..nth);
                start = nth + 1;
                after_word = start;
                continue;
            }
            while let Some(end) = ends.next_if(|end| *end <= letter.flow) {
                if end == letter.flow {
                    after_word = nth;
                }
            }
            if wrap == Wrap::Never || nth == start {
                continue;
            }
            // A space at the end of a line may stick out.
            let is_full = self.end_of(nth) - self.all[start].start > width + SLACK;
            if is_full && !(wrap == Wrap::Words && self.is_space(nth)) {
                let end = if after_word > start { after_word } else { nth };
                if after_word <= start && wrap == Wrap::Words && width == px(0.0) {
                    continue;
                }
                lines.push(start..end);
                start = end;
            }
        }
        lines.push(start..self.all.len());
        lines
    }

    /// Shortens a line to what fits in `room`, without the spaces it ends in.
    fn make_room(&self, line: &mut Range<usize>, room: Pixels) {
        let start = self.all.get(line.start).map_or(px(0.0), |l| l.start);
        while let Some(last) = line.clone().next_back() {
            if self.end_of(last) - start <= room && !self.is_space(last) {
                return;
            }
            line.end = last;
        }
    }

    /// Where each of `lines` is. Every one is as high as the text says, but for
    /// one with a formula that reaches further.
    fn rows(&self, parts: &[(SharedString, Look)], lines: &[Range<usize>]) -> Vec<Row> {
        let mut top = px(0.0);
        let row = |line: &Range<usize>| {
            let (mut above, mut below) = (self.baseline, self.line_height - self.baseline);
            for letter in &self.all[line.clone()] {
                let Sign::Math(nth) = letter.mark else {
                    continue;
                };
                let Some(formula) = parts
                    .get(letter.part)
                    .and_then(|(_, look)| look.math.as_ref())
                else {
                    continue;
                };
                let (piece, em) = (
                    &formula.pieces[nth],
                    self.fonts[letter.part].size * math::SCALE,
                );
                above = above.max(em * piece.above.max(math::LINE_ABOVE));
                below = below.max(em * piece.below.max(math::LINE_BELOW));
            }
            let row = Row {
                top,
                height: above + below,
                baseline: above,
            };
            top += row.height;
            row
        };
        lines.iter().map(row).collect()
    }

    /// How high `lines` are together.
    fn height(&self, parts: &[(SharedString, Look)], lines: &[Range<usize>]) -> Pixels {
        let last = self.rows(parts, lines).pop();
        last.map_or(px(0.0), |row| row.top + row.height)
    }

    /// How wide the widest of `lines` is, without the space it ends in.
    fn widest(&self, lines: &[Range<usize>]) -> Pixels {
        let width = |line: &Range<usize>| {
            let start = self.all.get(line.start).map_or(px(0.0), |l| l.start);
            let last = line.clone().rev().find(|nth| !self.is_space(*nth));
            last.map_or(px(0.0), |last| self.end_of(last) - start)
        };
        lines.iter().map(width).fold(px(0.0), Pixels::max)
    }
}

/// Where the parts of a line that lie together are: those of one frame, or of
/// one link.
fn stretches<T: PartialEq + Copy>(
    letters: &Letters,
    line: &Range<usize>,
    of: impl Fn(usize) -> Option<T>,
) -> Vec<(T, Range<usize>)> {
    let mut found: Vec<(T, Range<usize>)> = Vec::new();
    for nth in line.clone() {
        let Some(what) = of(letters.all[nth].part) else {
            continue;
        };
        match found.last_mut() {
            Some((last, letters)) if *last == what && letters.end == nth => letters.end += 1,
            _ => found.push((what, nth..nth + 1)),
        }
    }
    found
}

/// Where a line is, from the top of its text.
#[derive(Clone, Copy)]
struct Row {
    top: Pixels,
    height: Pixels,
    /// From its own top.
    baseline: Pixels,
}

pub struct Prepared {
    lines: Vec<Range<usize>>,
    rows: Vec<Row>,
    /// What the last line ends in when there are more.
    dots: Option<(Setting, Set)>,
    whole: Hitbox,
}

impl Element for Rich {
    type RequestLayoutState = Rc<Letters>;
    type PrepaintState = Prepared;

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
    ) -> (LayoutId, Rc<Letters>) {
        let letters = self.set(window);
        let wrap = self.wrap;
        // Lines that don't wrap are the same over any width.
        let natural =
            (wrap == Wrap::Never).then(|| letters.widest(&letters.lines(wrap, px(0.0))).ceil());
        if let Some(width) = self.within.or(natural) {
            let mut lines = letters.lines(wrap, width);
            lines.truncate(self.most);
            let lines = high(letters.height(&self.parts, &lines), window, cx);
            let mut style = Style {
                flex_shrink: 0.0,
                ..Style::default()
            };
            style.size.width = width.into();
            return (window.request_layout(style, [lines], cx), letters);
        }
        let (measured, most) = (letters.clone(), self.most);
        let rises = self.parts.iter().any(|(_, look)| look.math.is_some());
        let parts = if rises {
            self.parts.clone()
        } else {
            Vec::new()
        };
        let layout = window.request_measured_layout(Style::default(), move |known, room, _, _| {
            let width = known.width.or(match room.width {
                AvailableSpace::Definite(width) => Some(width),
                _ => None,
            });
            let mut lines = measured.lines(wrap, width.unwrap_or(measured.width));
            let widest = measured.widest(&lines);
            lines.truncate(most);
            size(
                width.map_or(widest, |width| widest.min(width)),
                measured.height(&parts, &lines),
            )
        });
        (layout, letters)
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        letters: &mut Rc<Letters>,
        window: &mut Window,
        _: &mut App,
    ) -> Prepared {
        let mut lines = letters.lines(self.wrap, bounds.size.width);
        let is_cut = lines.len() > self.most;
        lines.truncate(self.most);
        let dots = is_cut.then(|| {
            let setting = Setting::here(self.spacing, false, window);
            let dots = setting.set(ELLIPSIS, window);
            if let Some(line) = lines.last_mut() {
                letters.make_room(line, bounds.size.width - dots.width);
            }
            (setting, dots)
        });
        let rows = letters.rows(&self.parts, &lines);
        if let (Some(by), Some(first)) = (&self.lowers, rows.first()) {
            by.set(first.baseline - letters.baseline);
        }
        Prepared {
            rows,
            lines,
            dots,
            whole: window.insert_hitbox(bounds, HitboxBehavior::Normal),
        }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        letters: &mut Rc<Letters>,
        prepared: &mut Prepared,
        window: &mut Window,
        cx: &mut App,
    ) {
        let shown = window.content_mask().bounds;
        let line_bounds = |row: Row| {
            Bounds::new(
                point(bounds.origin.x, bounds.origin.y + row.top),
                size(bounds.size.width, row.height),
            )
        };
        if let Some((texts, key, wash)) = &self.selected {
            texts.place(self.placed(*key, bounds, letters, prepared));
            for (start, end) in texts.washed(*key) {
                window.paint_quad(fill(Bounds::from_corners(start, end), *wash));
            }
            window.set_cursor_style(CursorStyle::IBeam, &prepared.whole);
        }
        let mut links = Vec::new();
        for (line, row) in prepared.lines.iter().zip(&prepared.rows) {
            let place = line_bounds(*row);
            if place.bottom() < shown.top() || place.top() > shown.bottom() || line.is_empty() {
                continue;
            }
            self.paint_line((place, row.baseline), letters, line, &mut links, window, cx);
        }
        let last = prepared.lines.last().zip(prepared.rows.last());
        if let (Some((setting, dots)), Some((line, row))) = (&prepared.dots, last) {
            let place = line_bounds(*row);
            let start = letters.all.get(line.start).map_or(px(0.0), |l| l.start);
            let end = line.clone().next_back().map(|last| letters.end_of(last));
            let after = end.map_or(px(0.0), |end| end - start);
            setting.paint(
                &dots.glyphs,
                place.origin + point(after, row.baseline),
                window,
            );
        }
        self.listen(links, &prepared.whole, window, cx);
    }
}

impl Rich {
    fn placed(
        &self,
        key: TextKey,
        bounds: Bounds<Pixels>,
        letters: &Letters,
        prepared: &Prepared,
    ) -> Place {
        let line = |(line, row): (&Range<usize>, &Row)| {
            let start = letters.all.get(line.start).map_or(px(0.0), |l| l.start);
            let left = |at: Pixels| bounds.origin.x + at - start;
            let mut stops: Vec<_> = letters.all[line.clone()]
                .iter()
                .map(|letter| (letter.index, left(letter.start)))
                .collect();
            let (index, end) = match line.clone().next_back() {
                Some(last) => (
                    letters
                        .all
                        .get(line.end)
                        .map_or(letters.text.len(), |letter| letter.index),
                    left(letters.end_of(last)),
                ),
                None => (
                    letters
                        .all
                        .get(line.start)
                        .map_or(letters.text.len(), |letter| letter.index),
                    bounds.origin.x,
                ),
            };
            stops.push((index, end));
            PlacedLine {
                top: bounds.origin.y + row.top,
                bottom: bounds.origin.y + row.top + row.height,
                stops,
            }
        };
        Place {
            key,
            bounds,
            text: letters.text.clone(),
            lines: prepared
                .lines
                .iter()
                .zip(&prepared.rows)
                .map(line)
                .collect(),
        }
    }

    fn paint_line(
        &self,
        (place, baseline): (Bounds<Pixels>, Pixels),
        letters: &Letters,
        line: &Range<usize>,
        links: &mut Vec<(usize, Bounds<Pixels>)>,
        window: &mut Window,
        cx: &App,
    ) {
        let start = letters.all[line.start].start;
        let baseline = place.origin.y + baseline;
        let left = |at: Pixels| place.origin.x + at - start;
        let look = |part: usize| &self.parts[part].1;

        for (part, nths) in stretches(letters, line, |part| {
            look(part).framed.is_some().then_some(part)
        }) {
            let Some(frame) = look(part).framed else {
                continue;
            };
            // The box of an inline element is as high as its font.
            let Font { above, below, .. } = letters.fonts[part];
            let out = px(frame.above + if frame.border.is_some() { 1.0 } else { 0.0 });
            let mut quad = fill(
                Bounds::from_corners(
                    point(left(letters.all[nths.start].start), baseline - above - out),
                    point(left(letters.end_of(nths.end - 1)), baseline + below + out),
                ),
                frame.background,
            )
            .corner_radii(px(frame.radius));
            if let Some(border) = frame.border {
                quad = quad.border_widths(px(1.0)).border_color(border);
            }
            window.paint_quad(quad);
        }

        for nth in line.clone() {
            let letter = &letters.all[nth];
            let (Sign::Math(nth), Some(formula)) = (&letter.mark, &look(letter.part).math) else {
                continue;
            };
            let font_of = &letters.fonts[letter.part];
            let (at, em) = (left(letter.start), font_of.size * math::SCALE);
            let at = point(at, baseline);
            paint(&formula.pieces[*nth], at, em, font_of.color, window, cx);
        }
        // In a layer, the letters are put in order once, not one by one.
        window.paint_layer(|window| {
            for nth in line.clone() {
                let letter = &letters.all[nth];
                let font_of = &letters.fonts[letter.part];
                let Sign::Glyph(font, id, is_emoji) = letter.mark else {
                    continue;
                };
                let is_first = nth == 0 || letters.all[nth - 1].part != letter.part;
                let beside = match look(letter.part).framed {
                    Some(frame) if is_first => frame.side(),
                    _ => px(0.0),
                };
                let at = point(left(letter.start) + beside, baseline + letter.drop);
                let painted = if is_emoji {
                    window.paint_emoji(at, font, id, font_of.letters)
                } else {
                    window.paint_glyph(at, font, id, font_of.letters, font_of.color)
                };
                if let Err(error) = painted {
                    tracing::debug!(%error, "couldn't draw a letter");
                }
            }
        });

        for (part, nths) in stretches(letters, line, |part| look(part).struck.then_some(part)) {
            let font = &letters.fonts[part];
            let (from, to) = (
                left(letters.all[nths.start].start),
                left(letters.end_of(nths.end - 1)),
            );
            window.paint_strikethrough(
                point(from, baseline - font.size * 0.3),
                to - from,
                &StrikethroughStyle {
                    thickness: px(1.0),
                    color: Some(font.color),
                },
            );
        }
        for (part, nths) in stretches(letters, line, |part| look(part).underlined.then_some(part)) {
            let font = &letters.fonts[part];
            let (from, to) = (
                left(letters.all[nths.start].start),
                left(letters.end_of(nths.end - 1)),
            );
            window.paint_underline(
                point(from, baseline + font.size * 0.12),
                to - from,
                &UnderlineStyle {
                    thickness: px(1.0),
                    color: Some(font.color),
                    ..UnderlineStyle::default()
                },
            );
        }
        for (link, nths) in stretches(letters, line, |part| look(part).link) {
            let (from, to) = (
                left(letters.all[nths.start].start),
                left(letters.end_of(nths.end - 1)),
            );
            let spot = Bounds::from_corners(point(from, place.top()), point(to, place.bottom()));
            let hovered = spot.contains(&window.mouse_position());
            links.push((link, spot));
            if hovered && self.is_underlined {
                let font = &letters.fonts[letters.all[nths.start].part];
                window.paint_underline(
                    point(from, baseline + font.size * 0.12),
                    to - from,
                    &UnderlineStyle {
                        thickness: px(1.0),
                        color: Some(font.color),
                        wavy: false,
                    },
                );
            }
        }
    }

    /// Follows a link that is clicked, and underlines the one the pointer is on.
    fn listen(
        &self,
        links: Vec<(usize, Bounds<Pixels>)>,
        whole: &Hitbox,
        window: &mut Window,
        _: &mut App,
    ) {
        let (Some(follow), false) = (self.follow.clone(), links.is_empty()) else {
            return;
        };
        let links = Rc::new(links);
        let on = move |links: &[(usize, Bounds<Pixels>)], at: &Point<Pixels>| {
            links
                .iter()
                .find(|(_, spot)| spot.contains(at))
                .map(|(link, _)| *link)
        };
        let was = on(&links, &window.mouse_position());
        if was.is_some() {
            window.set_cursor_style(CursorStyle::PointingHand, whole);
        }
        let view = window.current_view();
        let hitbox = whole.clone();
        let spots = links.clone();
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
            let is = hitbox
                .is_hovered(window)
                .then(|| on(&spots, &event.position))
                .flatten();
            if phase.bubble() && is != was {
                cx.notify(view);
            }
        });
        let texts = self.selected.as_ref().map(|(texts, ..)| texts.clone());
        if texts.is_none() {
            let hitbox = whole.clone();
            window.on_mouse_event(move |event: &MouseDownEvent, phase, window, _| {
                if !phase.capture() {
                    return;
                }
                let here = hitbox.is_hovered(window).then_some(event.position);
                // Another text may have noted this very press.
                if here.is_some() || PRESSED.get() != Some(event.position) {
                    PRESSED.set(here);
                }
            });
        }
        let hitbox = whole.clone();
        window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
            let is_click = phase.bubble() && event.button == MouseButton::Left;
            if !is_click || !hitbox.is_hovered(window) {
                return;
            }
            let link = on(&links, &event.position);
            // Pressed on the same link, and nothing was selected since.
            let (pressed, is_any_selected) = match &texts {
                Some(texts) => (texts.pressed(), texts.is_any_selected()),
                None => (PRESSED.get(), false),
            };
            let pressed = pressed.and_then(|at| on(&links, &at));
            let is_pressed = pressed == link && !is_any_selected;
            if let Some(link) = link.filter(|_| is_pressed) {
                follow(link, window, cx);
            }
        });
    }
}
