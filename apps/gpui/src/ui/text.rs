//! Text as Chromium sets it: with letter-spacing, and on the same baseline
//! (docs/native/adr/0009-design-and-motion-tokens.md).

use std::cell::{Cell, OnceCell};
use std::panic::Location;
use std::sync::Arc;

use fleetify_tokens::typography::body;
use gpui::{
    point, px, relative, size, AlignSelf, AnyElement, App, Bounds, Display, Element, ElementId,
    Font, FontFeatures, GlobalElementId, Hsla, InspectorElementId, IntoElement, LayoutId, Pixels,
    Point, SharedString, Style, Styled, TextAlign, TextRun, Window, WindowTextSystem,
};

use crate::assets::FAMILY;
use crate::theme::Palette;

pub(super) const ELLIPSIS: &str = "…";

/// The app's own lettering, for the window and for what GPUI draws apart from
/// the element that it is in (`deferred`, tooltips): that doesn't inherit it.
pub fn lettered<E: Styled>(element: E, palette: Palette) -> E {
    element
        .font_family(FAMILY)
        .text_size(px(body::SIZE))
        .line_height(relative(body::LEADING))
        .text_color(palette.high())
}

/// One line of text in the style around it. By default it keeps its width.
pub struct Label {
    text: SharedString,
    /// CSS's `letter-spacing`, in ems.
    spacing: f32,
    cut: bool,
    tabular: bool,
}

/// A line of text. It has no line breaks: those in `text` become spaces.
pub fn label(text: impl Into<SharedString>) -> Label {
    Label {
        text: on_one_line(text.into()),
        spacing: 0.0,
        cut: false,
        tabular: false,
    }
}

/// The text with spaces for line breaks, as HTML has it. GPUI can't shape a
/// line with a break in it.
fn on_one_line(text: SharedString) -> SharedString {
    if text.contains(['\n', '\r']) {
        text.replace(['\n', '\r'], " ").into()
    } else {
        text
    }
}

/// The text with one space for several, as HTML shows it.
pub fn closed_up(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

impl Label {
    /// Sets the letters `ems` further apart.
    pub fn spacing(mut self, ems: f32) -> Self {
        self.spacing = ems;
        self
    }

    /// Lets the line be narrower than its text, which then ends in "…".
    pub fn cut(mut self) -> Self {
        self.cut = true;
        self
    }

    /// Makes every digit as wide as the others.
    pub fn tabular(mut self) -> Self {
        self.tabular = true;
        self
    }
}

thread_local! {
    /// Whether what is drawn now changes its size with every frame ([`growing`]).
    static GROWS: Cell<bool> = const { Cell::new(false) };
}

/// `child`, whose texts and logos change their size with every frame while it
/// `grows`. Each size of a letter or a logo has to be drawn once before it can be
/// shown, so they go in steps until it rests. Where the letters stand stays exact:
/// that is found once, at one size, and goes along with the text's.
pub fn growing(grows: bool, child: impl IntoElement) -> Growing {
    Growing {
        grows,
        child: child.into_any_element(),
    }
}

/// Whether what is drawn now is in something that [`growing`] says grows.
pub(super) fn is_growing() -> bool {
    GROWS.get()
}

pub struct Growing {
    grows: bool,
    child: AnyElement,
}

impl Growing {
    fn with<T>(&mut self, draw: impl FnOnce(&mut AnyElement) -> T) -> T {
        let before = GROWS.replace(self.grows);
        let drawn = draw(&mut self.child);
        GROWS.set(before);
        drawn
    }
}

impl Element for Growing {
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
        (self.with(|child| child.request_layout(window, cx)), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.with(|child| {
            child.prepaint(window, cx);
        });
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        (): &mut (),
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.with(|child| child.paint(window, cx));
    }
}

/// The text style where an element is.
#[derive(Clone, PartialEq)]
pub(super) struct Setting {
    pub run: TextRun,
    pub size: Pixels,
    pub line_height: Pixels,
    pub spacing: Pixels,
    /// The window's device pixels in one of ours.
    pub scale: f32,
    /// Whether its letters go in steps of their size ([`growing`]).
    pub steps: bool,
}

impl Setting {
    /// The size at which a text that grows is set.
    const ANY: Pixels = px(16.0);

    /// The size that its letters are drawn in.
    pub fn letters(&self) -> Pixels {
        const STEP: f32 = 0.5;
        if self.steps {
            px((f32::from(self.size) / STEP).round().max(1.0) * STEP)
        } else {
            self.size
        }
    }

    pub fn here(spacing: f32, tabular: bool, window: &Window) -> Self {
        let style = window.text_style();
        let size = style.font_size.to_pixels(window.rem_size());
        let mut run = style.to_run(0);
        let mut features = Vec::new();
        if tabular {
            features.push(("tnum".to_owned(), 1));
        }
        if spacing != 0.0 {
            // Letters that are set apart don't join.
            features.extend(["liga", "clig"].map(|name| (name.to_owned(), 0)));
        }
        if !features.is_empty() {
            run.font.features = FontFeatures(Arc::new(features));
        }
        Self {
            run,
            size,
            line_height: style
                .line_height
                .to_pixels(style.font_size, window.rem_size()),
            spacing: size * spacing,
            scale: window.scale_factor(),
            steps: GROWS.get(),
        }
    }

    pub fn color(&self) -> Hsla {
        self.run.color
    }

    pub fn set(&self, text: &str, window: &Window) -> Set {
        let run = TextRun {
            len: text.len(),
            ..self.run.clone()
        };
        // GPUI keeps the lines of the last frame, each at its size.
        let (size, more) = if self.steps {
            (Self::ANY, self.size / Self::ANY)
        } else {
            (self.size, 1.0)
        };
        let line = window
            .text_system()
            .shape_line(SharedString::new(text), size, &[run], None);
        let glyphs: Vec<_> = line
            .runs
            .iter()
            .flat_map(|run| run.glyphs.iter().map(move |glyph| (run.font_id, glyph)))
            .enumerate()
            .map(|(nth, (font, glyph))| Glyph {
                font,
                id: glyph.id,
                at: glyph.position * more + point(self.spacing * nth as f32, px(0.0)),
                index: glyph.index,
                emoji: glyph.is_emoji,
            })
            .collect();
        Set {
            width: line.width * more + self.spacing * glyphs.len() as f32,
            above: (f32::from(line.ascent) * more * self.scale).round(),
            below: (f32::from(line.descent) * more * self.scale).round(),
            glyphs,
        }
    }

    /// Where the baseline is in a line box: whole ascents and descents, and the
    /// smaller half of what the line height adds above the text.
    pub fn baseline(&self, set: &Set) -> Pixels {
        let free = f32::from(self.line_height) * self.scale - set.above - set.below;
        px(((free / 2.0).floor() + set.above) / self.scale)
    }

    /// Paints what fits in `width` of the letters after the first `start`, and
    /// "…" after them.
    fn paint_cut(
        &self,
        set: &Set,
        start: usize,
        width: Pixels,
        from: Point<Pixels>,
        window: &mut Window,
    ) {
        let dots = self.set(ELLIPSIS, window);
        let start_of = |nth: usize| set.glyphs.get(nth).map_or(set.width, |glyph| glyph.at.x);
        let room = start_of(start) + width - dots.width;
        // A letter fits when the next one would start within the room.
        let ends = (start + 1..=set.glyphs.len()).map(start_of);
        let end = start + ends.take_while(|end| *end <= room).count();
        let from = from - point(start_of(start), px(0.0));
        self.paint(&set.glyphs[start..end], from, window);
        self.paint(&dots.glyphs, from + point(start_of(end), px(0.0)), window);
    }

    pub fn paint(&self, glyphs: &[Glyph], from: Point<Pixels>, window: &mut Window) {
        // In a layer, the letters are put in order once, not one by one.
        let size = self.letters();
        window.paint_layer(|window| {
            for glyph in glyphs {
                let at = from + glyph.at;
                // It was shaped with this font, so the only failure is a full
                // atlas; the frame then lacks a letter.
                let painted = if glyph.emoji {
                    window.paint_emoji(at, glyph.font, glyph.id, size)
                } else {
                    window.paint_glyph(at, glyph.font, glyph.id, size, self.color())
                };
                if let Err(error) = painted {
                    tracing::debug!(%error, "couldn't draw a letter");
                }
            }
        });
    }
}

/// A line of text with every letter in its place.
pub(super) struct Set {
    pub glyphs: Vec<Glyph>,
    pub width: Pixels,
    /// The font's ascent and descent, in whole device pixels.
    pub above: f32,
    pub below: f32,
}

pub(super) struct Glyph {
    pub font: gpui::FontId,
    pub id: gpui::GlyphId,
    /// From the start of the line's baseline.
    pub at: Point<Pixels>,
    /// Its first byte in the text.
    pub index: usize,
    pub emoji: bool,
}

/// The layout of a box that is as high as it says, with the parts of a pixel
/// that GPUI would round away ([`super::strut`]).
pub(super) fn high(height: Pixels, window: &mut Window, cx: &mut App) -> LayoutId {
    let pixel = 1.0 / window.scale_factor();
    let mut style = Style {
        flex_shrink: 0.0,
        aspect_ratio: Some(pixel / f32::from(height)),
        ..Style::default()
    };
    style.size.width = px(pixel).into();
    style.margin.right = px(-pixel).into();
    window.request_layout(style, None, cx)
}

/// As [`high`], but as wide as it says.
fn wide(width: Pixels, window: &mut Window, cx: &mut App) -> LayoutId {
    let pixel = 1.0 / window.scale_factor();
    let mut style = Style {
        flex_shrink: 0.0,
        aspect_ratio: Some(f32::from(width) / pixel),
        align_self: Some(AlignSelf::Start),
        ..Style::default()
    };
    style.size.height = px(pixel).into();
    window.request_layout(style, None, cx)
}

/// How far a line may be over its box before it is cut: what rounding makes.
pub(super) const SLACK: Pixels = px(1.0);

impl Element for Label {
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
        let setting = Setting::here(self.spacing, self.tabular, window);
        let width = setting.set(&self.text, window).width;
        let mut style = Style {
            display: Display::Flex,
            flex_shrink: if self.cut { 1.0 } else { 0.0 },
            ..Style::default()
        };
        if self.cut {
            style.min_size.width = px(0.0).into();
            style.max_size.width = gpui::relative(1.0).into();
        }
        let mut sides = vec![high(setting.line_height, window, cx)];
        if width > px(0.0) {
            sides.push(wide(width, window, cx));
        }
        (window.request_layout(style, sides, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        (): &mut (),
        _: &mut Window,
        _: &mut App,
    ) {
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (): &mut (),
        (): &mut (),
        window: &mut Window,
        _: &mut App,
    ) {
        let setting = Setting::here(self.spacing, self.tabular, window);
        let set = setting.set(&self.text, window);
        let from = bounds.origin + point(px(0.0), setting.baseline(&set));
        if !self.cut || set.width <= bounds.size.width + SLACK {
            setting.paint(&set.glyphs, from, window);
            return;
        }
        setting.paint_cut(&set, 0, bounds.size.width, from, window);
    }
}

/// Text over as many lines as its width needs, each in the middle if the style
/// around it says so.
pub struct Paragraph {
    text: SharedString,
    spacing: f32,
    within: Option<Pixels>,
    room: Pixels,
    most: usize,
    /// The spaces in the text that a line ends at whatever its width.
    breaks: Vec<usize>,
}

/// A paragraph that keeps the lines of its text (`white-space: pre-wrap`).
pub fn written(text: &str) -> Paragraph {
    let text = text.replace('\r', "").replace('\t', "    ");
    let breaks = text.match_indices('\n').map(|(at, _)| at).collect();
    Paragraph {
        breaks,
        ..paragraph(text)
    }
}

pub fn paragraph(text: impl Into<SharedString>) -> Paragraph {
    Paragraph {
        text: on_one_line(text.into()),
        spacing: 0.0,
        within: None,
        room: px(0.0),
        most: usize::MAX,
        breaks: Vec::new(),
    }
}

impl Paragraph {
    /// Sets the letters `ems` further apart.
    pub fn spacing(mut self, ems: f32) -> Self {
        self.spacing = ems;
        self
    }

    /// Says how wide it is going to be. Its height then keeps the parts of a
    /// pixel that lines of an uneven height add up to.
    pub fn within(mut self, width: Pixels) -> Self {
        self.within = Some(width);
        self
    }

    /// Says how wide it can be at least. If all of it fits in there, its height
    /// is that of a line, with the parts of a pixel it has.
    pub fn in_room_of(mut self, width: f32) -> Self {
        self.room = px(width);
        self
    }

    /// Shows this many lines at most, the last of which then ends in "…".
    pub fn most(mut self, lines: usize) -> Self {
        self.most = lines;
        self
    }
}

/// How high a line is where CSS says `line-height: normal`, in parts of the
/// font's size.
pub fn natural_height(font: &Font, window: &Window) -> f32 {
    let size = px(100.0);
    let system = window.text_system();
    let id = system.resolve_font(font);
    let (above, below) = (system.ascent(id, size), system.descent(id, size));
    (f32::from(above) + f32::from(below).abs()) / 100.0
}

/// How wide a line of `text` is, in a font of the size `size`.
pub fn width_of(text: &str, font: Font, size: f32, window: &Window) -> f32 {
    wide_in(window.text_system(), text, font, size)
}

/// The same by the window's texts alone.
pub fn wide_in(system: &WindowTextSystem, text: &str, font: Font, size: f32) -> f32 {
    let run = TextRun {
        len: text.len(),
        font,
        color: gpui::black(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let text = on_one_line(SharedString::new(text));
    let line = system.shape_line(text, px(size), &[run], None);
    line.width.into()
}

/// How wide `text` has to be for lines of about the same length, no more of them
/// than in the width `most` (`text-wrap: balance`).
pub fn balanced(text: &str, font: &Font, size: f32, most: f32, window: &Window) -> f32 {
    let mut starts = ends_of(text);
    starts.push(text.len());
    let width = |line: &str| width_of(line.trim_end(), font.clone(), size, window);
    // How many lines it takes, and how wide the widest is.
    let lines = |room: f32| {
        let (mut from, mut count, mut widest) = (0, 1, 0.0_f32);
        for pair in starts.windows(2) {
            if width(&text[from..pair[1]]) > room {
                widest = widest.max(width(&text[from..pair[0]]));
                from = pair[0];
                count += 1;
            }
        }
        (count, widest.max(width(&text[from..])))
    };
    let (count, mut found) = lines(most);
    let (mut least, mut enough) = (0.0, most);
    while enough - least > 1.0 {
        let between = f32::midpoint(least, enough);
        let (needs, widest) = lines(between);
        if needs > count || widest > between {
            least = between;
        } else {
            (enough, found) = (between, widest);
        }
    }
    found
}

/// Whether a line of ASCII may end between `one` and `next`, as Chromium has
/// it: not at a slash, so an address stays whole.
fn ends_between(before: Option<char>, one: char, next: char) -> bool {
    match one {
        ' ' | '\t' => next != ' ' && next != '\t',
        '-' if next.is_ascii_digit() => before.is_some_and(|c| c.is_ascii_alphanumeric()),
        '-' => next.is_ascii_alphabetic(),
        '?' => next.is_ascii_alphanumeric(),
        _ => false,
    }
}

/// Where a line of `text` may end: the bytes a next one may start with.
pub(super) fn ends_of(text: &str) -> Vec<usize> {
    let mut found = Vec::new();
    let mut others = if text.is_ascii() {
        None
    } else {
        Some(unicode_linebreak::linebreaks(text).peekable())
    };
    let mut before = None;
    let mut chars = text.char_indices().peekable();
    while let Some((_, one)) = chars.next() {
        let Some(&(at, next)) = chars.peek() else {
            break;
        };
        let may = if one.is_ascii() && next.is_ascii() {
            ends_between(before, one, next)
        } else {
            others.as_mut().is_some_and(|others| {
                while others.next_if(|(end, _)| *end < at).is_some() {}
                others.peek().is_some_and(|(end, _)| *end == at)
            })
        };
        if may {
            found.push(at);
        }
        before = Some(one);
    }
    found
}

/// The glyphs of each line when `set` has `width`: broken where a line may end,
/// or within a word that is too long for a line of its own. A line also ends at
/// each of `breaks`.
fn wrapped(text: &str, breaks: &[usize], set: &Set, width: Pixels) -> Vec<std::ops::Range<usize>> {
    let end_of = |nth: usize| set.glyphs.get(nth).map_or(set.width, |glyph| glyph.at.x);
    let is_space = |nth: usize| text[set.glyphs[nth].index..].starts_with(' ');
    // Most texts fit, and need none.
    let ends = OnceCell::new();
    let mut lines = Vec::new();
    let mut start = 0;
    for (nth, glyph) in set.glyphs.iter().enumerate() {
        // A space at the end of a line may stick out.
        let too_wide = end_of(nth + 1) - end_of(start) > width + SLACK && !is_space(nth);
        if too_wide && nth > start {
            let ends = ends.get_or_init(|| ends_of(text));
            let may_start = |nth: &usize| ends.binary_search(&set.glyphs[*nth].index).is_ok();
            let break_at = (start + 1..=nth).rev().find(may_start).unwrap_or(nth);
            lines.push(start..break_at);
            start = break_at;
        }
        if breaks.binary_search(&glyph.index).is_ok() {
            lines.push(start..nth + 1);
            start = nth + 1;
        }
    }
    lines.push(start..set.glyphs.len());
    lines
}

impl Element for Paragraph {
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
        let setting = Setting::here(self.spacing, false, window);
        let set = setting.set(&self.text, window);
        let fits = set.width <= self.room;
        if let Some(width) = self.within.or(fits.then_some(set.width)) {
            let lines = wrapped(&self.text, &self.breaks, &set, width)
                .len()
                .min(self.most);
            let lines = high(setting.line_height * lines as f32, window, cx);
            let mut style = Style::default();
            style.size.width = width.into();
            return (window.request_layout(style, [lines], cx), ());
        }
        let (text, breaks, most) = (self.text.clone(), self.breaks.clone(), self.most);
        let layout = window.request_measured_layout(Style::default(), move |known, room, _, _| {
            let width = known.width.or(match room.width {
                gpui::AvailableSpace::Definite(width) => Some(width),
                _ => None,
            });
            let width = width.unwrap_or(set.width);
            let lines = wrapped(&text, &breaks, &set, width).len().min(most);
            size(set.width.min(width), setting.line_height * lines as f32)
        });
        (layout, ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        (): &mut (),
        _: &mut Window,
        _: &mut App,
    ) {
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (): &mut (),
        (): &mut (),
        window: &mut Window,
        _: &mut App,
    ) {
        let setting = Setting::here(self.spacing, false, window);
        let set = setting.set(&self.text, window);
        let baseline = setting.baseline(&set);
        // How much of a line's free room is before it.
        let before = match window.text_style().text_align {
            TextAlign::Left => 0.0,
            TextAlign::Center => 0.5,
            TextAlign::Right => 1.0,
        };
        let start_of = |nth: usize| set.glyphs.get(nth).map_or(set.width, |glyph| glyph.at.x);
        let lines = wrapped(&self.text, &self.breaks, &set, bounds.size.width);
        let is_cut = lines.len() > self.most;
        let strike = setting.run.strikethrough;
        for (nth, line) in lines.into_iter().take(self.most).enumerate() {
            let start = start_of(line.start);
            let down = setting.line_height * nth as f32 + baseline;
            if is_cut && nth + 1 == self.most {
                let from = bounds.origin + point(px(0.0), down);
                setting.paint_cut(&set, line.start, bounds.size.width, from, window);
                continue;
            }
            let aside = if before > 0.0 {
                // The space that a line ends with sticks out.
                let is_space = |nth: usize| self.text[set.glyphs[nth].index..].starts_with(' ');
                let end = line.clone().rev().find(|nth| !is_space(*nth));
                let end = end.map_or(start, |nth| start_of(nth + 1));
                ((bounds.size.width - (end - start)) * before).max(px(0.0))
            } else {
                px(0.0)
            };
            let from = bounds.origin + point(aside - start, down);
            if let Some(mut strike) = strike {
                strike.color.get_or_insert(setting.color());
                // Through the middle of the small letters, as browsers do.
                let up = setting.size * 0.3;
                let width = start_of(line.end) - start;
                let from = bounds.origin + point(aside, down - up);
                window.paint_strikethrough(from, width, &strike);
            }
            setting.paint(&set.glyphs[line], from, window);
        }
    }
}
