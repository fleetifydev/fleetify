//! TeX math, set as KaTeX sets it: every letter, rule and shape of a formula
//! with its place, for a UI to draw with KaTeX's own fonts.
//!
//! RaTeX reads and sets it. It does no I/O and has limits of its own for how
//! deep and how large a formula gets.

use std::collections::HashMap;
use std::ops::RangeInclusive;
use std::sync::Arc;

use ratex_font::{get_char_metrics, katex_ttf_glyph_char, FontId};
use ratex_layout::layout_box::BoxContent;
use ratex_layout::{
    layout_with_fallback_metrics, to_display_list, validate_layout, FallbackGlyphMetrics,
    LayoutBox, LayoutOptions,
};
use ratex_parser::parse_node::AtomFamily;
use ratex_parser::{ParseNode, Parser};
use ratex_types::{Color, DisplayItem, DisplayList, MathStyle, PathCommand};

/// How large math is, of the text around it, as in KaTeX's style sheet.
pub const SCALE: f32 = 1.21;
/// How far a line with math reaches from its baseline at least: KaTeX's
/// `line-height` of 1.2 around its main font.
pub const LINE_ABOVE: f32 = 0.9155;
pub const LINE_BELOW: f32 = 0.2845;
/// The colour of what can't be read, as KaTeX's `errorColor`.
pub const UNREAD: u32 = 0xcc_00_00;

/// How often a formula is read again at the most, each time without a command
/// that isn't known.
const MOST_UNKNOWN: usize = 32;
/// Stands for the colour of the text around the formula. No TeX makes it.
const HERE: Color = Color::new(-1.0, 0.0, 0.0, 1.0);

/// A formula, ready to draw. All lengths are in ems of math: [`SCALE`] times
/// the size of the text.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct Formula {
    /// The parts between which a line can end: after a relation or an operator.
    /// A formula in a block of its own has one.
    pub pieces: Vec<MathPiece>,
    /// The numbers at the right edge of a block's place.
    pub tags: Option<MathPiece>,
    /// Letters that none of KaTeX's fonts has. With their sizes
    /// ([`typeset`]'s `foreign`) the formula has the right room for them.
    pub foreign: Vec<String>,
}

/// A part of a formula that stays on one line.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct MathPiece {
    /// The byte of the TeX that it starts with, so that it can be copied.
    pub from: u32,
    pub width: f32,
    /// How far it reaches from the baseline.
    pub above: f32,
    pub below: f32,
    pub marks: Vec<MathMark>,
}

/// Something to draw. `x` counts from the piece's left edge and `y` from its
/// baseline, downwards. Without a colour, as `0xRRGGBBAA`, it has the text's.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum MathMark {
    /// A letter on the baseline `y`, in a font of `size`.
    Letter {
        letter: String,
        font: MathFont,
        x: f32,
        y: f32,
        size: f32,
        color: Option<u32>,
    },
    /// A filled rectangle, such as a fraction's line. A browser draws none
    /// thinner than a pixel.
    Bar {
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        color: Option<u32>,
    },
    /// A shape: filled, or drawn with a line of [`STROKE`] px.
    Shape {
        steps: Vec<MathStep>,
        is_filled: bool,
        color: Option<u32>,
    },
}

/// How wide the line of a shape is that isn't filled, in px.
pub const STROKE: f32 = 1.5;

#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum MathStep {
    Move {
        x: f32,
        y: f32,
    },
    Line {
        x: f32,
        y: f32,
    },
    Quad {
        control_x: f32,
        control_y: f32,
        x: f32,
        y: f32,
    },
    Cubic {
        first_x: f32,
        first_y: f32,
        second_x: f32,
        second_y: f32,
        x: f32,
        y: f32,
    },
    Close,
}

/// KaTeX's fonts, and the text's own for letters that they lack.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum MathFont {
    Ams,
    Caligraphic,
    CaligraphicBold,
    Fraktur,
    FrakturBold,
    Main,
    MainBold,
    MainItalic,
    MainBoldItalic,
    MathItalic,
    MathBoldItalic,
    SansSerif,
    SansSerifBold,
    SansSerifItalic,
    Script,
    Size1,
    Size2,
    Size3,
    Size4,
    Typewriter,
    Text,
}

impl MathFont {
    /// The font that RaTeX calls `name`, or the text's if it lacks `letter`.
    fn with(name: &str, letter: char) -> Self {
        let named = FontId::parse(name);
        if named
            .and_then(|font| get_char_metrics(font, letter.into()))
            .is_none()
        {
            return Self::Text;
        }
        match name {
            "AMS-Regular" => Self::Ams,
            "Caligraphic-Regular" => Self::Caligraphic,
            "Caligraphic-Bold" => Self::CaligraphicBold,
            "Fraktur-Regular" => Self::Fraktur,
            "Fraktur-Bold" => Self::FrakturBold,
            "Main-Regular" => Self::Main,
            "Main-Bold" => Self::MainBold,
            "Main-Italic" => Self::MainItalic,
            "Main-BoldItalic" => Self::MainBoldItalic,
            "Math-Italic" => Self::MathItalic,
            "Math-BoldItalic" => Self::MathBoldItalic,
            "SansSerif-Regular" => Self::SansSerif,
            "SansSerif-Bold" => Self::SansSerifBold,
            "SansSerif-Italic" => Self::SansSerifItalic,
            "Script-Regular" => Self::Script,
            "Size1-Regular" => Self::Size1,
            "Size2-Regular" => Self::Size2,
            "Size3-Regular" => Self::Size3,
            "Size4-Regular" => Self::Size4,
            "Typewriter-Regular" => Self::Typewriter,
            _ => Self::Text,
        }
    }

    /// Its name, which is its family's too: each is one of its own
    /// (scripts/native/math-fonts.py). `None` for the text's.
    pub fn name(self) -> Option<&'static str> {
        Some(match self {
            Self::Ams => "FleetifyMath-AMS",
            Self::Caligraphic => "FleetifyMath-Caligraphic",
            Self::CaligraphicBold => "FleetifyMath-CaligraphicBold",
            Self::Fraktur => "FleetifyMath-Fraktur",
            Self::FrakturBold => "FleetifyMath-FrakturBold",
            Self::Main => "FleetifyMath-Main",
            Self::MainBold => "FleetifyMath-MainBold",
            Self::MainItalic => "FleetifyMath-MainItalic",
            Self::MainBoldItalic => "FleetifyMath-MainBoldItalic",
            Self::MathItalic => "FleetifyMath-MathItalic",
            Self::MathBoldItalic => "FleetifyMath-MathBoldItalic",
            Self::SansSerif => "FleetifyMath-SansSerif",
            Self::SansSerifBold => "FleetifyMath-SansSerifBold",
            Self::SansSerifItalic => "FleetifyMath-SansSerifItalic",
            Self::Script => "FleetifyMath-Script",
            Self::Size1 => "FleetifyMath-Size1",
            Self::Size2 => "FleetifyMath-Size2",
            Self::Size3 => "FleetifyMath-Size3",
            Self::Size4 => "FleetifyMath-Size4",
            Self::Typewriter => "FleetifyMath-Typewriter",
            Self::Text => return None,
        })
    }
}

/// How large a letter of another font is, in ems.
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ForeignSize {
    pub width: f32,
    pub above: f32,
    pub below: f32,
}

/// Sets `tex`, in a block of its own or in a line of text. `foreign` has the
/// sizes of the letters that KaTeX's fonts lack, where they are known.
///
/// A command that isn't known shows in [`UNREAD`], as in KaTeX. `None` if the
/// rest can't be read either: then all of it shows so, as it is written.
pub fn typeset(
    tex: &str,
    is_block: bool,
    foreign: &HashMap<String, ForeignSize>,
) -> Option<Formula> {
    let written = tex;
    let tex = &disguised(written);
    let (mut nodes, is_as_written) = read(tex)?;
    let style = match is_block {
        true => MathStyle::Display,
        false => MathStyle::Text,
    };
    let set = Setter {
        options: LayoutOptions {
            style,
            color: HERE,
            ..LayoutOptions::default()
        },
        foreign: sizes(foreign),
    };
    let tag = match nodes.last() {
        Some(ParseNode::Tag { .. }) if is_block => nodes.pop(),
        _ => None,
    };
    let whole = set.lay_out(&nodes)?;
    let (pieces, mut tags) = match is_block {
        true => {
            let (piece, tags) = with_tags(&whole);
            (vec![piece], tags)
        }
        false => {
            let mut from = 0;
            let set = |(nth, (part, starts)): (usize, (LayoutBox, Option<usize>))| {
                if nth > 0 {
                    from = next_start(tex, from, starts.filter(|_| is_as_written));
                }
                MathPiece {
                    from: u32::try_from(from).unwrap_or(u32::MAX),
                    ..piece(&to_display_list(&part))
                }
            };
            let parts = parts(&nodes, whole).into_iter().enumerate();
            (parts.map(set).collect(), None)
        }
    };
    if let Some(tag) = tag {
        tags = Some(piece(&to_display_list(&set.lay_out(&[tag])?)));
    }
    // On the formula's baseline, whatever its own height is.
    if let (Some(tags), [own]) = (&mut tags, &*pieces) {
        (tags.above, tags.below) = (own.above, own.below);
    }
    let mut formula = Formula {
        pieces,
        tags,
        foreign: Vec::new(),
    };
    if tex != written {
        formula.undisguise();
    }
    formula.foreign = formula.foreign_letters();
    Some(formula)
}

/// The letters that KaTeX's fonts lack, but that RaTeX gives the width of a
/// Latin one like them, whatever size they are measured to have: they would
/// stand on each other.
const LIKE_LATIN: &str = "АБВГДЕЖЗИЙКЛМНОПРСТУФХЦЧШЩЪЫЬЭЮЯабвгдежзийклмнопрстуфхцчшщъыьэюяÐÞðþ";
/// RaTeX gets one of these in the place of each. It has no width for them, and
/// they are as long in UTF-8.
const DISGUISES: RangeInclusive<char> = '\u{780}'..='\u{7c3}';

fn disguised(text: &str) -> String {
    if text.contains(|letter| DISGUISES.contains(&letter)) {
        return text.to_owned();
    }
    let disguise = |letter| {
        let mut both = LIKE_LATIN.chars().zip(DISGUISES);
        both.find(|(own, _)| *own == letter).map(|(_, to)| to)
    };
    let letters = text.chars();
    letters.map(|own| disguise(own).unwrap_or(own)).collect()
}

/// Where in `tex` the piece after the one at `last` starts: at `known` if that
/// can be, else with the next letter.
fn next_start(tex: &str, last: usize, known: Option<usize>) -> usize {
    let after = |at: usize| tex.get(at..).filter(|_| at > last);
    if let Some(rest) = known.and_then(after) {
        return tex.len() - rest.trim_start().len();
    }
    let next = tex[last..].char_indices().nth(1);
    next.map_or(tex.len(), |(length, _)| last + length)
}

/// Reads `tex`. What isn't a command shows as its name. The other says whether
/// it was read as it is written.
fn read(tex: &str) -> Option<(Vec<ParseNode>, bool)> {
    let mut tex = tex.to_owned();
    let has_links = without_links(&mut tex);
    for nth in 0..MOST_UNKNOWN {
        let error = match Parser::new(&tex).parse() {
            Ok(nodes) => return Some((nodes, nth == 0 && !has_links)),
            Err(error) => error,
        };
        let name = error.message.strip_prefix("Undefined control sequence: ")?;
        let at = error.loc.as_ref().map(|at| at.start..at.end)?;
        // One that a macro of the formula made has no place in it.
        if tex.get(at.clone())? != name {
            return None;
        }
        let letters = name.strip_prefix('\\')?;
        if !letters.chars().all(char::is_alphanumeric) {
            return None;
        }
        tex.replace_range(at, &unread_name(letters));
    }
    None
}

/// A command that isn't known, as TeX that shows its name.
fn unread_name(letters: &str) -> String {
    format!("\\textcolor{{#{UNREAD:06x}}}{{\\text{{\\textbackslash {letters}}}}}")
}

/// Puts the name of a link's command in its place: an answer's formula may lead
/// nowhere, as in KaTeX. Says whether there was one.
fn without_links(tex: &mut String) -> bool {
    let mut has_links = false;
    for (command, arguments) in [("\\href", 2), ("\\url", 1)] {
        let mut from = 0;
        for _ in 0..MOST_UNKNOWN {
            let Some(at) = tex[from..].find(command).map(|at| from + at) else {
                break;
            };
            from = at + command.len();
            let end = (0..arguments).try_fold(from, |at, _| end_of_group(tex, at));
            if let Some(end) = end {
                let shown = unread_name(&command[1..]);
                tex.replace_range(at..end, &shown);
                from = at + shown.len();
                has_links = true;
            }
        }
    }
    has_links
}

/// Where the `{…}` ends that follows `at`.
fn end_of_group(tex: &str, at: usize) -> Option<usize> {
    let rest = tex[at..].trim_start();
    let start = tex.len() - rest.len();
    let mut depth = 0_u32;
    let mut is_escaped = false;
    for (at, letter) in rest.char_indices() {
        match letter {
            _ if is_escaped => {
                is_escaped = false;
                continue;
            }
            '\\' => is_escaped = true,
            '{' => depth += 1,
            '}' => depth = depth.checked_sub(1)?,
            _ => {}
        }
        if depth == 0 {
            return (letter == '}').then_some(start + at + 1);
        }
    }
    None
}

fn sizes(foreign: &HashMap<String, ForeignSize>) -> Arc<HashMap<char, FallbackGlyphMetrics>> {
    let size = |(letter, size): (&String, &ForeignSize)| {
        let metrics = FallbackGlyphMetrics {
            width: size.width.into(),
            height: size.above.into(),
            depth: size.below.into(),
        };
        disguised(letter).chars().next().map(|to| (to, metrics))
    };
    Arc::new(foreign.iter().filter_map(size).collect())
}

struct Setter {
    options: LayoutOptions,
    foreign: Arc<HashMap<char, FallbackGlyphMetrics>>,
}

impl Setter {
    /// `None` for what is too large to draw.
    fn lay_out(&self, nodes: &[ParseNode]) -> Option<LayoutBox> {
        let foreign = self.foreign.clone();
        let whole = layout_with_fallback_metrics(nodes, &self.options, foreign);
        validate_layout(&whole).ok().map(|()| whole)
    }
}

/// What a line can end after.
#[derive(Clone, Copy, PartialEq)]
enum Class {
    Operator,
    Relation,
    /// After it, an operator is a sign.
    Opens,
    /// Before it, an operator is a sign.
    Closes,
    Other,
}

/// `None` for space.
fn class(node: &ParseNode) -> Option<Class> {
    Some(match node {
        ParseNode::Atom { family, .. } => match family {
            AtomFamily::Bin => Class::Operator,
            AtomFamily::Rel => Class::Relation,
            AtomFamily::Open => Class::Opens,
            // Neither goes with an operator.
            AtomFamily::Punct => Class::Opens,
            AtomFamily::Close => Class::Closes,
            AtomFamily::Inner => Class::Other,
        },
        ParseNode::MClass { mclass, .. } => match mclass.as_str() {
            "mbin" => Class::Operator,
            "mrel" => Class::Relation,
            "mopen" | "mpunct" | "mop" => Class::Opens,
            "mclose" => Class::Closes,
            _ => Class::Other,
        },
        ParseNode::XArrow { .. } => Class::Relation,
        ParseNode::Op { .. } | ParseNode::OperatorName { .. } => Class::Opens,
        ParseNode::SpacingNode { .. } | ParseNode::Kern { .. } => return None,
        _ => Class::Other,
    })
}

/// Where a relation or an operator ends in the TeX.
fn end_of(node: &ParseNode) -> Option<usize> {
    match node {
        ParseNode::Atom { loc, .. }
        | ParseNode::MClass { loc, .. }
        | ParseNode::XArrow { loc, .. } => loc.as_ref().map(|at| at.end),
        _ => None,
    }
}

/// Cuts a line of math where KaTeX does: after each relation and operator, with
/// the space that follows it. Each part has where it starts in the TeX, as far
/// as that is known.
fn parts(nodes: &[ParseNode], whole: LayoutBox) -> Vec<(LayoutBox, Option<usize>)> {
    let BoxContent::HBox(boxes) = &whole.content else {
        return vec![(whole, None)];
    };
    let classes: Vec<_> = nodes.iter().map(class).collect();
    let mut cuts = Vec::new();
    // Whether the last thing that isn't space ends its part.
    let mut ends = false;
    let mut starts = None;
    let mut at = 0;
    for (nth, node) in nodes.iter().enumerate() {
        let is_kern = |at: usize| matches!(boxes.get(at), Some(one) if matches!(one.content, BoxContent::Kern));
        // The space that comes with the classes has a box of its own.
        if classes[nth].is_some() && is_kern(at) {
            at += 1;
        }
        if let ParseNode::SpacingNode { text, .. } = node {
            ends &= text != "~" && text != "\\nobreakspace" && text != "\\nobreak";
        }
        if let Some(class) = classes[nth] {
            if std::mem::take(&mut ends) {
                cuts.push((at, starts));
            }
            ends = match class {
                Class::Relation => true,
                Class::Operator => {
                    let before = classes[..nth].iter().rev().flatten().next();
                    let after = classes[nth + 1..].iter().flatten().next();
                    matches!(before, Some(Class::Closes | Class::Other))
                        && matches!(after, Some(Class::Opens | Class::Other | Class::Operator))
                }
                _ => false,
            };
            starts = end_of(node);
        }
        at += 1;
    }
    // Something in it has more boxes than it should: it stays whole.
    if at != boxes.len() || cuts.is_empty() {
        return vec![(whole, None)];
    }
    cuts.push((boxes.len(), None));
    let mut from = (0, None);
    let part = |to: (usize, Option<usize>)| {
        let (first, starts) = std::mem::replace(&mut from, to);
        let boxes = &boxes[first..to.0];
        let most = |of: fn(&LayoutBox) -> f64| boxes.iter().map(of).fold(0.0, f64::max);
        let part = LayoutBox {
            width: boxes.iter().map(|one| one.width).sum(),
            height: most(|one| one.height),
            depth: most(|one| one.depth),
            content: BoxContent::HBox(boxes.to_vec()),
            color: whole.color,
        };
        (part, starts)
    };
    cuts.into_iter().map(part).collect()
}

/// A formula in a block, and the numbers of its rows. RaTeX puts those right
/// beside it, and a browser at the edge of the page.
fn with_tags(whole: &LayoutBox) -> (MathPiece, Option<MathPiece>) {
    let mut list = to_display_list(whole);
    let array = match &whole.content {
        BoxContent::HBox(boxes) if boxes.len() == 1 => &boxes[0],
        _ => whole,
    };
    let (inner, gap, tags) = match array.content {
        BoxContent::Array {
            array_inner_width,
            tag_gap_em,
            tag_col_width,
            tags_left: false,
            ..
        } if tag_col_width > 0.0 => (array_inner_width, tag_gap_em, tag_col_width),
        _ => return (piece(&list), None),
    };
    let from = inner + gap;
    let is_tag = |item: &DisplayItem| match item {
        DisplayItem::GlyphPath { x, .. }
        | DisplayItem::Line { x, .. }
        | DisplayItem::Rect { x, .. }
        | DisplayItem::Path { x, .. } => *x >= from - 0.001,
    };
    let (mut numbers, own) = list.items.into_iter().partition::<Vec<_>, _>(is_tag);
    for item in &mut numbers {
        match item {
            DisplayItem::GlyphPath { x, .. }
            | DisplayItem::Line { x, .. }
            | DisplayItem::Rect { x, .. }
            | DisplayItem::Path { x, .. } => *x -= from,
        }
    }
    list.items = own;
    list.width = inner;
    let numbers = DisplayList {
        items: numbers,
        width: tags,
        ..list
    };
    (piece(&list), Some(piece(&numbers)))
}

fn piece(list: &DisplayList) -> MathPiece {
    let mut marks = Vec::with_capacity(list.items.len());
    for item in &list.items {
        put(item, list.height, &mut marks);
    }
    MathPiece {
        from: 0,
        width: list.width as f32,
        above: list.height as f32,
        below: list.depth as f32,
        marks,
    }
}

/// Adds `item` to `marks`, with its place counted from the `baseline`.
fn put(item: &DisplayItem, baseline: f64, marks: &mut Vec<MathMark>) {
    match item {
        DisplayItem::GlyphPath {
            x,
            y,
            scale,
            font,
            char_code,
            color,
        } => {
            let letter = FontId::parse(font).map_or_else(
                || char::from_u32(*char_code).unwrap_or(char::REPLACEMENT_CHARACTER),
                |font| katex_ttf_glyph_char(font, *char_code),
            );
            marks.push(MathMark::Letter {
                letter: letter.to_string(),
                font: MathFont::with(font, letter),
                x: *x as f32,
                y: (y - baseline) as f32,
                size: *scale as f32,
                color: of(color),
            });
        }
        DisplayItem::Line {
            x,
            y,
            width,
            thickness,
            color,
            dashed,
        } => {
            // Its middle is at `y`.
            let mut bar = |from: f64, width: f64| {
                marks.push(MathMark::Bar {
                    x: from as f32,
                    y: (y - thickness / 2.0 - baseline) as f32,
                    width: width as f32,
                    height: *thickness as f32,
                    color: of(color),
                });
            };
            let dash = 4.0 * thickness;
            // As many as RaTeX counts for one that is upright.
            if !dashed || dash <= 0.0 || width / dash > 10_000.0 {
                return bar(*x, *width);
            }
            let mut from = 0.0;
            while from < *width {
                bar(x + from, dash.min(width - from));
                from += 2.0 * dash;
            }
        }
        DisplayItem::Rect {
            x,
            y,
            width,
            height,
            color,
        } => marks.push(MathMark::Bar {
            x: *x as f32,
            y: (y - baseline) as f32,
            width: *width as f32,
            height: *height as f32,
            color: of(color),
        }),
        DisplayItem::Path {
            x,
            y,
            commands,
            fill,
            color,
        } => {
            let at = |dx: f64, dy: f64| ((x + dx) as f32, (y + dy - baseline) as f32);
            let mut steps = Vec::with_capacity(commands.len());
            let mut shape = |steps: Vec<MathStep>| {
                if !steps.is_empty() {
                    let (is_filled, color) = (*fill, of(color));
                    marks.push(MathMark::Shape {
                        steps,
                        is_filled,
                        color,
                    });
                }
            };
            for command in commands {
                // The parts of an arrow can go around in different ways, and
                // would cut each other out in one shape.
                if *fill && matches!(command, PathCommand::MoveTo { .. }) {
                    shape(std::mem::take(&mut steps));
                }
                steps.push(step(command, at));
            }
            shape(steps);
        }
    }
}

fn step(command: &PathCommand, at: impl Fn(f64, f64) -> (f32, f32)) -> MathStep {
    match *command {
        PathCommand::MoveTo { x, y } => {
            let (x, y) = at(x, y);
            MathStep::Move { x, y }
        }
        PathCommand::LineTo { x, y } => {
            let (x, y) = at(x, y);
            MathStep::Line { x, y }
        }
        PathCommand::QuadTo { x1, y1, x, y } => {
            let ((control_x, control_y), (x, y)) = (at(x1, y1), at(x, y));
            MathStep::Quad {
                control_x,
                control_y,
                x,
                y,
            }
        }
        PathCommand::CubicTo {
            x1,
            y1,
            x2,
            y2,
            x,
            y,
        } => {
            let ((first_x, first_y), (second_x, second_y)) = (at(x1, y1), at(x2, y2));
            let (x, y) = at(x, y);
            MathStep::Cubic {
                first_x,
                first_y,
                second_x,
                second_y,
                x,
                y,
            }
        }
        PathCommand::Close => MathStep::Close,
    }
}

/// `None` for the colour of the text.
fn of(color: &Color) -> Option<u32> {
    let part = |part: f32| (part.clamp(0.0, 1.0) * 255.0).round() as u32;
    (*color != HERE).then(|| {
        let Color { r, g, b, a } = *color;
        part(r) << 24 | part(g) << 16 | part(b) << 8 | part(a)
    })
}

impl Formula {
    fn undisguise(&mut self) {
        let pieces = self.pieces.iter_mut().chain(&mut self.tags);
        for mark in pieces.flat_map(|piece| &mut piece.marks) {
            if let MathMark::Letter { letter, .. } = mark {
                let mut both = LIKE_LATIN.chars().zip(DISGUISES);
                if let Some((own, _)) = both.find(|(_, to)| letter.starts_with(*to)) {
                    *letter = own.to_string();
                }
            }
        }
    }

    fn foreign_letters(&self) -> Vec<String> {
        let mut found: Vec<String> = Vec::new();
        for mark in self.pieces.iter().chain(&self.tags).flat_map(|p| &p.marks) {
            if let MathMark::Letter {
                letter,
                font: MathFont::Text,
                ..
            } = mark
            {
                if !found.contains(letter) {
                    found.push(letter.clone());
                }
            }
        }
        found
    }
}
