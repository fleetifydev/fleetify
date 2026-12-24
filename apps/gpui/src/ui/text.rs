//! Text as Chromium sets it: with letter-spacing, and on the same baseline
//! (docs/native/adr/0009-design-and-motion-tokens.md).

use std::panic::Location;
use std::sync::Arc;

use fleetify_tokens::typography::body;
use gpui::{
    point, px, relative, size, AlignSelf, App, Bounds, Display, Element, ElementId, Font,
    FontFeatures, GlobalElementId, Hsla, InspectorElementId, LayoutId, Pixels, Point, SharedString,
    Style, Styled, TextAlign, TextRun, Window,
};

use crate::assets::FAMILY;
use crate::theme::Palette;

const ELLIPSIS: &str = "…";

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

/// The text style where an element is.
pub(super) struct Setting {
    pub run: TextRun,
    pub size: Pixels,
    pub line_height: Pixels,
    pub spacing: Pixels,
    /// The window's device pixels in one of ours.
    pub scale: f32,
}

impl Setting {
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
        let line =
            window
                .text_system()
                .shape_line(SharedString::new(text), self.size, &[run], None);
        let glyphs: Vec<_> = line
            .runs
            .iter()
            .flat_map(|run| run.glyphs.iter().map(move |glyph| (run.font_id, glyph)))
            .enumerate()
            .map(|(nth, (font, glyph))| Glyph {
                font,
                id: glyph.id,
                at: glyph.position + point(self.spacing * nth as f32, px(0.0)),
                index: glyph.index,
                emoji: glyph.is_emoji,
            })
            .collect();
        Set {
            width: line.width + self.spacing * glyphs.len() as f32,
            above: (f32::from(line.ascent) * self.scale).round(),
            below: (f32::from(line.descent) * self.scale).round(),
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

    fn paint(&self, glyphs: &[Glyph], from: Point<Pixels>, window: &mut Window) {
        for glyph in glyphs {
            let at = from + glyph.at;
            // It was shaped with this font, so the only failure is a full
            // atlas; the frame then lacks a letter.
            let painted = if glyph.emoji {
                window.paint_emoji(at, glyph.font, glyph.id, self.size)
            } else {
                window.paint_glyph(at, glyph.font, glyph.id, self.size, self.color())
            };
            if let Err(error) = painted {
                tracing::debug!(%error, "couldn't draw a letter");
            }
        }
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
}

pub fn paragraph(text: impl Into<SharedString>) -> Paragraph {
    Paragraph {
        text: on_one_line(text.into()),
        spacing: 0.0,
        within: None,
        room: px(0.0),
        most: usize::MAX,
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

    /// Shows this many lines at most, the last of which then ends in "…". It
    /// needs its width ([`within`](Self::within)).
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
    let run = TextRun {
        len: text.len(),
        font,
        color: gpui::black(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let text = on_one_line(SharedString::new(text));
    let line = window
        .text_system()
        .shape_line(text, px(size), &[run], None);
    line.width.into()
}

/// The glyphs of each line when `set` has `width`: broken after a space, or
/// within a word that is too long for a line of its own.
fn wrapped(text: &str, set: &Set, width: Pixels) -> Vec<std::ops::Range<usize>> {
    let end_of = |nth: usize| set.glyphs.get(nth).map_or(set.width, |glyph| glyph.at.x);
    let is_space = |nth: usize| text[set.glyphs[nth].index..].starts_with(' ');
    let mut lines = Vec::new();
    let mut start = 0;
    let mut after_space = 0;
    for nth in 0..set.glyphs.len() {
        // A space at the end of a line may stick out.
        let too_wide = end_of(nth + 1) - end_of(start) > width + SLACK && !is_space(nth);
        if too_wide && nth > start {
            let break_at = if after_space > start {
                after_space
            } else {
                nth
            };
            lines.push(start..break_at);
            start = break_at;
        }
        if is_space(nth) {
            after_space = nth + 1;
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
            let lines = wrapped(&self.text, &set, width).len().min(self.most);
            let lines = high(setting.line_height * lines as f32, window, cx);
            let mut style = Style::default();
            style.size.width = width.into();
            return (window.request_layout(style, [lines], cx), ());
        }
        let text = self.text.clone();
        let layout = window.request_measured_layout(Style::default(), move |known, room, _, _| {
            let width = known.width.or(match room.width {
                gpui::AvailableSpace::Definite(width) => Some(width),
                _ => None,
            });
            let width = width.unwrap_or(set.width);
            let lines = wrapped(&text, &set, width).len();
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
        let is_centered = window.text_style().text_align == TextAlign::Center;
        let start_of = |nth: usize| set.glyphs.get(nth).map_or(set.width, |glyph| glyph.at.x);
        let lines = wrapped(&self.text, &set, bounds.size.width);
        let is_cut = lines.len() > self.most;
        for (nth, line) in lines.into_iter().take(self.most).enumerate() {
            let start = start_of(line.start);
            let down = setting.line_height * nth as f32 + baseline;
            if is_cut && nth + 1 == self.most {
                let from = bounds.origin + point(px(0.0), down);
                setting.paint_cut(&set, line.start, bounds.size.width, from, window);
                continue;
            }
            let aside = if is_centered {
                // The space that a line ends with sticks out.
                let is_space = |nth: usize| self.text[set.glyphs[nth].index..].starts_with(' ');
                let end = line.clone().rev().find(|nth| !is_space(*nth));
                let end = end.map_or(start, |nth| start_of(nth + 1));
                ((bounds.size.width - (end - start)) / 2.0).max(px(0.0))
            } else {
                px(0.0)
            };
            let from = bounds.origin + point(aside - start, down);
            setting.paint(&set.glyphs[line], from, window);
        }
    }
}
