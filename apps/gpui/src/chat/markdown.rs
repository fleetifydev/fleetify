//! Markdown as the chat shows it (`message/markdown-body.tsx`).

use std::cell::Cell;
use std::rc::Rc;

use fleetify_content::diagram;
use fleetify_content::links::{ImageSource, LinkTarget};
use fleetify_content::markdown::{Content, Kind};
use fleetify_content::math::{self, Formula};
use fleetify_tokens::typography::{body, size as sizes, tracking, weight};
use gpui::{
    div, prelude::*, px, relative, rgb, rgba, AnyElement, App, Div, FontWeight, Hsla, Pixels,
    SharedString, Stateful, Window,
};

use crate::assets::{serif, Icon};
use crate::chat::code::coloured;
use crate::chat::ink::{stacked, Flow, Ink};
use crate::state::follow_link;
use crate::theme::hsla;
use crate::ui::button::pressable;
use crate::ui::icon::icon;
use crate::ui::math::formula;
use crate::ui::picture::{fitted, Fetched};
use crate::ui::rich::{lowered, rich, Frame, Look, Wrap};
use crate::ui::scroll::Sideways;
use crate::ui::text::label;

/// How far a list's items are in.
const INDENT: f32 = 20.0;

/// `text` as blocks.
pub fn markdown(text: &SharedString, ink: &Ink, window: &mut Window, cx: &mut App) -> Flow {
    let (content, blocks) = ink.read(text);
    let ink = &ink.with_wides(blocks.wides());
    let mut flows = Vec::new();
    let top: Vec<_> = content.blocks().map(|(at, _)| at).collect();
    let mut rest = &top[..];
    while let Some(&first) = rest.first() {
        let is_inline = |at: &&usize| is_inline(&content.nodes[**at].kind);
        let inline = rest.iter().take_while(is_inline).count();
        // Text that stands in no paragraph goes on to the next block.
        let (now, others) = rest.split_at(inline.max(1));
        rest = others;
        let (content, source, notes) = (content.clone(), text.clone(), blocks.clone());
        let now = now.to_vec();
        let make = move |ink: &Ink, window: &mut Window, cx: &mut App| {
            let writer = Writer {
                content: &content,
                notes: notes.notes(),
                source: &source,
                ink,
                beside: Cell::default(),
            };
            let mut flows = writer.blocks(&now, ink.width, Around::Page, window, cx);
            flows.pop()
        };
        flows.extend(if inline > 0 {
            make(ink, window, cx)
        } else {
            blocks.block(first, ink, window, cx, make)
        });
    }
    let flow = stacked(flows, ink.palette.scale);
    if !ink.measure.is_serif {
        return flow;
    }
    let body = div().w_full().font_family(serif(cx)).child(flow.body);
    Flow::new(flow.top, flow.bottom, body)
}

/// What a text stands in.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Around {
    Page,
    Item,
    Quote,
}

struct Writer<'a> {
    content: &'a Content,
    /// The blocks that footnotes lead to.
    notes: &'a [(usize, String)],
    /// The text itself, which tells its footnotes from another's.
    source: &'a SharedString,
    ink: &'a Ink,
    /// What the marker of an item waits for: how low its first line is.
    beside: Cell<Option<Rc<Cell<Pixels>>>>,
}

/// The text of a paragraph, with where its links go.
#[derive(Default)]
struct Inline {
    parts: Vec<(SharedString, Look)>,
    links: Vec<LinkTarget>,
}

/// A piece of a paragraph: text, or an image between it.
enum Piece {
    Text(Inline),
    Image {
        source: ImageSource,
        description: String,
    },
}

fn is_inline(kind: &Kind) -> bool {
    match kind {
        Kind::Text(_)
        | Kind::Emphasis
        | Kind::Strong
        | Kind::Strikethrough
        | Kind::Superscript
        | Kind::Code(_)
        | Kind::Break
        | Kind::Link { .. }
        | Kind::Image { .. } => true,
        Kind::Math { block, .. } => !block,
        _ => false,
    }
}

/// What a footnote of the text `source` goes by in the transcript: the start of
/// that stays the same while the rest is still being written.
fn note_in(source: &str, name: &str) -> SharedString {
    const START: usize = 120;
    let start: String = source.chars().take(START).collect();
    format!("{name} {start}").into()
}

impl Writer<'_> {
    /// Has the page find `flow`, the block at `at`, if a footnote leads there.
    fn noted(&self, at: usize, flow: Flow) -> Flow {
        let names = self.notes.iter().filter(|(block, _)| *block == at);
        let watched = names
            .filter_map(|(_, name)| self.ink.kept.watch(&note_in(self.source, name)))
            .next();
        let Some(watched) = watched else { return flow };
        let body = div().relative().w_full().child(flow.body).child(watched);
        Flow::new(flow.top, flow.bottom, body)
    }

    fn blocks(
        &self,
        nodes: &[usize],
        width: f32,
        around: Around,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<Flow> {
        let mut flows = Vec::new();
        let mut rest = nodes;
        while let Some((&first, others)) = rest.split_first() {
            let inline = rest
                .iter()
                .take_while(|at| is_inline(&self.content.nodes[**at].kind))
                .count();
            if inline > 0 {
                // Text that stands in no paragraph has no space around it.
                let color = match around {
                    Around::Quote => self.ink.palette.low(),
                    _ => self.ink.color(),
                };
                let body = self.paragraph(&rest[..inline], width, color, window, cx);
                flows.push(Flow::new(0.0, 0.0, body));
                rest = &rest[inline..];
                continue;
            }
            let block = self.block(first, width, around, window, cx);
            // Only what an item starts with is beside its marker.
            self.beside.take();
            flows.extend(block.map(|flow| self.noted(first, flow)));
            rest = others;
        }
        flows
    }

    fn inside(&self, at: usize) -> Vec<usize> {
        self.content.children(at).map(|(at, _)| at).collect()
    }

    fn block(
        &self,
        at: usize,
        width: f32,
        around: Around,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Flow> {
        let ink = self.ink;
        let flow = match &self.content.nodes[at].kind {
            Kind::Paragraph => {
                let body = self.paragraph(&self.inside(at), width, ink.color(), window, cx);
                Flow::new(0.0, ink.sized(ink.measure.gap), body)
            }
            Kind::Heading { level } => self.heading(at, *level, width, window, cx),
            Kind::Quote => {
                const LINE: f32 = 2.0;
                const IN: f32 = 16.0;
                let width = width - LINE - ink.sized(IN);
                let flows = self.blocks(&self.inside(at), width, Around::Quote, window, cx);
                let inside = stacked(flows, ink.palette.scale);
                let body = div()
                    .w_full()
                    .pl(px(ink.sized(IN)))
                    .border_l_2()
                    .border_color(hsla(ink.palette.theme.color.border.strong))
                    .child(inside.body);
                let beside = ink.sized(14.0);
                Flow::new(inside.top.max(beside), inside.bottom.max(beside), body)
            }
            Kind::List { start } => self.list(at, *start, width, window, cx),
            Kind::CodeBlock {
                language,
                text,
                diagram,
            } => {
                let text = SharedString::from(text);
                let body = if *diagram {
                    self.diagram(&text, window, cx)
                } else {
                    code_block(language, text, ink, window, cx)
                };
                Flow::new(ink.sized(12.0), ink.sized(12.0), body)
            }
            Kind::Math { tex, .. } => self.math(tex, width, around, window, cx),
            Kind::Table => {
                let body = self.table(at, width, window, cx);
                Flow::new(ink.sized(12.0), ink.sized(12.0), body)
            }
            Kind::Rule => {
                let line = div().w_full().h(px(1.0)).bg(ink.card_line());
                Flow::new(ink.sized(16.0), ink.sized(16.0), line)
            }
            _ => return None,
        };
        Some(flow)
    }

    fn heading(&self, at: usize, level: u8, width: f32, window: &Window, cx: &App) -> Flow {
        let [first, second, third] = self.ink.measure.headings;
        let (size, weight, spacing, top, bottom) = match level {
            1 => (first, 700.0, tracking::MINUS_25, 8.0, 12.0),
            2 => (second, 650.0, -0.018, 24.0, 10.0),
            3 => (third, 600.0, tracking::MINUS_10, 18.0, 8.0),
            // The React UI gives these no look of their own.
            _ => (sizes::S13, 400.0, 0.0, 0.0, 0.0),
        };
        let is_page = self.ink.measure.is_page;
        let (size, weight, spacing, top, bottom) = match level {
            _ if !is_page => (size, weight, spacing, top, bottom),
            1 => (first, 600.0, 0.0, 0.0, 12.0),
            2 => (second, 600.0, 0.0, 24.0, 8.0),
            3 => (third, 600.0, 0.0, 18.0, 6.0),
            4 => (sizes::S13, 600.0, 0.0, 14.0, 4.0),
            _ => (size, weight, spacing, top, bottom),
        };
        let (weight, spacing) = if self.ink.measure.is_serif && level <= 3 {
            (600.0, tracking::MINUS_10)
        } else {
            (weight, spacing)
        };
        let look = Look {
            color: Some(self.ink.palette.high()),
            weight: Some(FontWeight(weight)),
            ..Look::default()
        };
        let mut inline = Inline::default();
        for at in self.inside(at) {
            self.inline(at, &look, &mut inline, window, cx);
        }
        let text = self.text(inline, false).spacing(spacing).within(px(width));
        let body = div()
            .text_size(px(self.ink.sized(size)))
            .line_height(relative(match (is_page, level) {
                (true, 1) => 1.3,
                (true, _) => 1.65,
                (false, _) => 1.5,
            }))
            .when(is_page && level == 2, |body| {
                body.pb(px(5.0)).border_b_1().border_color(self.ink.line())
            })
            .child(text);
        Flow::new(self.ink.sized(top), self.ink.sized(bottom), body)
    }

    fn list(
        &self,
        at: usize,
        start: Option<u32>,
        width: f32,
        window: &mut Window,
        cx: &mut App,
    ) -> Flow {
        let scale = self.ink.palette.scale;
        let indent = self.ink.sized(INDENT);
        let mut flows = Vec::new();
        for (nth, item) in (0..).zip(self.inside(at)) {
            let checked = match self.content.nodes[item].kind {
                Kind::ListItem { checked } => checked,
                _ => None,
            };
            let mut nodes = self.inside(item);
            let boxed = checked.map(|on| (on, self.leading_text(&mut nodes)));
            let room = width - indent;
            let mut inside = Vec::new();
            let lower = Rc::default();
            self.beside.set(Some(Rc::clone(&lower)));
            if let Some((on, text)) = boxed {
                inside.push(Flow::new(0.0, 0.0, self.task(on, &text, room, window, cx)));
            }
            inside.extend(self.blocks(&nodes, room, Around::Item, window, cx));
            let inside = stacked(inside, scale);
            let marker = self.marker(start.map(|start| start + nth));
            let body = div()
                .relative()
                .w_full()
                .pl(px(indent))
                .child(inside.body)
                .child(div().absolute().inset_0().child(lowered(lower, marker)));
            let flow = Flow::new(inside.top, inside.bottom.max(self.ink.sized(5.0)), body);
            flows.push(self.noted(item, flow));
        }
        let all = stacked(flows, scale);
        Flow::new(
            all.top,
            all.bottom.max(self.ink.sized(self.ink.measure.gap)),
            all.body,
        )
    }

    /// Takes the text that an item starts with, in a paragraph or not.
    fn leading_text(&self, nodes: &mut Vec<usize>) -> Vec<usize> {
        match nodes.first().map(|at| (*at, &self.content.nodes[*at].kind)) {
            Some((at, Kind::Paragraph)) => {
                nodes.remove(0);
                self.inside(at)
            }
            _ => {
                let inline = nodes
                    .iter()
                    .take_while(|at| is_inline(&self.content.nodes[**at].kind))
                    .count();
                nodes.drain(..inline).collect()
            }
        }
    }

    /// An item's bullet, or its number, left of it.
    fn marker(&self, number: Option<u32>) -> AnyElement {
        let color = if self.ink.measure.has_pale_marks {
            self.ink.palette.dim()
        } else {
            self.ink.palette.high()
        };
        let place = div()
            .absolute()
            .top_0()
            .text_size(px(self.ink.sized(self.ink.measure.size)))
            .line_height(relative(self.ink.measure.leading))
            .text_color(color);
        match number {
            Some(number) => place
                .right_full()
                .mr(px(-self.ink.sized(INDENT)))
                .flex()
                .child(label(format!("{number}. ")).tabular())
                .into_any_element(),
            None => {
                // Where and how large Chromium draws a disc beside this text.
                const ACROSS: f32 = 5.0;
                const LEFT: f32 = INDENT - 16.0;
                place
                    .left(px(self.ink.sized(LEFT)))
                    .mt(px(self.ink.sized(self.ink.measure.mark_top)))
                    .size(px(self.ink.sized(ACROSS)))
                    .rounded_full()
                    .bg(color)
                    .into_any_element()
            }
        }
    }

    /// A task with its box, which can't be ticked here.
    fn task(
        &self,
        on: bool,
        text: &[usize],
        width: f32,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        const BESIDE: f32 = 4.0;
        let ticked = task_box(on).absolute().top(px(6.0)).left_0();
        let lower = self.beside.take().unwrap_or_default();
        self.beside.set(Some(Rc::clone(&lower)));
        let color = self.ink.palette.high();
        let room = width - BOX - BESIDE;
        div()
            .relative()
            .w_full()
            .pl(px(BOX + BESIDE))
            .child(self.paragraph(text, room, color, window, cx))
            .child(div().absolute().inset_0().child(lowered(lower, ticked)))
            .into_any_element()
    }

    /// Text over `width`, with the images between it below each other.
    fn paragraph(
        &self,
        nodes: &[usize],
        width: f32,
        color: Hsla,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let look = Look {
            color: Some(color),
            ..Look::default()
        };
        let mut pieces = Vec::new();
        let mut inline = Inline::default();
        for at in nodes {
            if let Kind::Image {
                source,
                description,
                ..
            } = &self.content.nodes[*at].kind
            {
                if *source != ImageSource::Description {
                    pieces.push(Piece::Text(std::mem::take(&mut inline)));
                    pieces.push(Piece::Image {
                        source: source.clone(),
                        description: description.clone(),
                    });
                    continue;
                }
            }
            self.inline(*at, &look, &mut inline, window, cx);
        }
        pieces.push(Piece::Text(inline));
        let mut beside = self.beside.take();
        let mut body = div()
            .flex()
            .flex_col()
            .items_start()
            .w_full()
            .text_size(px(self.ink.sized(self.ink.measure.size)))
            .line_height(relative(self.ink.measure.leading));
        for piece in pieces {
            let beside = beside.take();
            body = match piece {
                Piece::Text(inline) if inline.parts.is_empty() => body,
                Piece::Text(inline) => {
                    let text = self.text(inline, false).within(px(width));
                    body.child(text.lowering(beside))
                }
                Piece::Image {
                    source,
                    description,
                } => body.children(self.image(&source, description, width, window, cx)),
            };
        }
        body.into_any_element()
    }

    fn image(
        &self,
        source: &ImageSource,
        description: String,
        width: f32,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<AnyElement> {
        let ink = self.ink;
        // The text is a column, so it needs a box (`fitted`).
        let shown = |picture, window: &mut Window, cx: &mut App| {
            let shown = fitted(picture, width, None, window, cx);
            Some(div().child(shown).into_any_element())
        };
        match source {
            ImageSource::Load(src) => {
                let picture = ink.kept.picture(src)?;
                shown(picture, window, cx)
            }
            ImageSource::Ask { url, host } => {
                match ink.kept.fetched(url) {
                    Some(Fetched::Here(picture)) => return shown(picture, window, cx),
                    Some(Fetched::Missing) => {
                        return Some(ink.plain(description, ink.palette.med()).into_any_element())
                    }
                    Some(Fetched::Underway) => return None,
                    None => {}
                }
                // Its host learns then that the user looks at this.
                let (kept, url) = (ink.kept.clone(), url.clone());
                let runtime = ink.state.read(cx).runtime.clone();
                let view = window.current_view();
                let text = format!("Load image from {host}");
                let button = pressable(ink.id("image"), text.clone())
                    .px(px(9.0))
                    .py(px(3.0))
                    .rounded(px(6.0))
                    .border_1()
                    .border_color(ink.card_line())
                    .bg(ink.palette.srf())
                    .text_color(ink.palette.med())
                    .text_size(px(sizes::S12))
                    .child(label(text))
                    .on_click(move |_, _, cx| kept.fetch(url.clone(), &runtime, view, cx));
                let title = (!description.is_empty()).then_some(description);
                Some(match title {
                    Some(title) => crate::ui::tooltip::titled(button, title).into_any_element(),
                    None => button.into_any_element(),
                })
            }
            ImageSource::Description => None,
        }
    }

    fn inline(&self, at: usize, look: &Look, into: &mut Inline, window: &Window, cx: &App) {
        let ink = self.ink;
        let mut put = |text: &str, look: Look| into.parts.push((text.to_owned().into(), look));
        let look = match &self.content.nodes[at].kind {
            Kind::Text(text) => return put(text, look.clone()),
            Kind::Break => return put("\n", look.clone()),
            Kind::Code(text) => return put(text, self.code(look)),
            Kind::Math { tex, .. } => {
                let look = match formula(tex, false, window, cx) {
                    Some(formula) => Look {
                        math: Some(formula),
                        ..look.clone()
                    },
                    None => unread(look),
                };
                return put(tex, look);
            }
            Kind::Image { description, .. } => return put(description, look.clone()),
            Kind::Emphasis => Look {
                italic: true,
                ..look.clone()
            },
            Kind::Strong => Look {
                weight: Some(FontWeight(if ink.measure.is_serif {
                    650.0
                } else {
                    f32::from(weight::SEMIBOLD)
                })),
                color: Some(ink.palette.high()),
                ..look.clone()
            },
            Kind::Strikethrough => Look {
                struck: true,
                ..look.clone()
            },
            Kind::Superscript => Look {
                scale: Some(0.75),
                raised: 0.5,
                ..look.clone()
            },
            Kind::Link { target, .. } => {
                into.links.push(target.clone());
                Look {
                    color: Some(rgb(0x58_a6_ff).into()),
                    link: Some(into.links.len() - 1),
                    ..look.clone()
                }
            }
            _ => return,
        };
        for (at, _) in self.content.children(at) {
            self.inline(at, &look, into, window, cx);
        }
    }

    /// A formula in a block of its own, with the numbers of its rows at the
    /// edge. One that is wider than the text scrolls sideways.
    fn math(
        &self,
        tex: &str,
        width: f32,
        around: Around,
        window: &mut Window,
        cx: &mut App,
    ) -> Flow {
        let ink = self.ink;
        // Only a list gives it the size and colour of the text.
        let (size, leading, color) = match around {
            Around::Item => (ink.measure.size, ink.measure.leading, ink.color()),
            Around::Quote => (body::SIZE, body::LEADING, ink.palette.low()),
            Around::Page => (body::SIZE, body::LEADING, ink.palette.high()),
        };
        let size = ink.sized(size);
        let look = Look {
            color: Some(color),
            ..Look::default()
        };
        let Some(formula) = formula(tex, true, window, cx) else {
            let tex = tex.split_whitespace().collect::<Vec<_>>().join(" ");
            let text = ink.text(vec![(tex.into(), unread(&look))], false);
            let text = div()
                .text_size(px(size))
                .line_height(relative(leading))
                .child(text.within(px(width)));
            return Flow::new(0.0, 0.0, text);
        };
        // Its lines are as high as the formula, whatever the text's are.
        let place = || div().text_size(px(size)).line_height(px(0.0));
        let em = size * math::SCALE;
        let own: f32 = formula.pieces.iter().map(|piece| piece.width * em).sum();
        let tags = formula.tags.as_ref().map(|tags| tags.width * em);
        // As much on both sides, so that the formula stays in the middle.
        let whole = own + 2.0 * tags.map_or(0.0, |tags| tags + em);
        let numbers = formula.tags.clone().map(|tags| {
            let math = Some(Rc::new(Formula {
                pieces: vec![tags],
                tags: None,
                foreign: Vec::new(),
            }));
            let look = Look {
                math,
                ..look.clone()
            };
            let numbers = rich(vec![(SharedString::default(), look)]).wrap(Wrap::Never);
            place().absolute().top_0().right_0().child(numbers)
        });
        let math = Some(formula);
        let parts = vec![(tex.to_owned().into(), Look { math, ..look })];
        let body = place()
            .relative()
            .w(px(whole.max(width)))
            .flex()
            .justify_center()
            .child(ink.text(parts, false).wrap(Wrap::Never))
            .children(numbers);
        let body = if whole > width {
            wide(ink, body, |area| area, window, cx).into_any_element()
        } else {
            body.into_any_element()
        };
        Flow::new(size, size, body)
    }

    /// Code within a line.
    fn code(&self, look: &Look) -> Look {
        let ink = self.ink;
        Look {
            family: Some(ink.mono.clone()),
            scale: Some(0.86),
            spacing: Some(tracking::MINUS_5),
            color: Some(ink.palette.high()),
            framed: Some(Frame {
                background: ink.palette.srf(),
                border: Some(ink.line()),
                radius: 5.0,
                beside: 6.0,
                above: 2.0,
            }),
            ..look.clone()
        }
    }

    fn text(&self, inline: Inline, boxed: bool) -> crate::ui::rich::Rich {
        let text = self.ink.text(inline.parts, boxed);
        if inline.links.is_empty() {
            return text;
        }
        let links = Rc::new(inline.links);
        let (state, session) = (self.ink.state.clone(), self.ink.session.clone());
        let (kept, source) = (self.ink.kept.clone(), self.source.clone());
        text.on_link(move |nth, window, cx| match links.get(nth) {
            Some(LinkTarget::Anchor(name)) => {
                kept.go_to(note_in(&source, name));
                window.refresh();
            }
            Some(target) => follow_link(&state, &session, target, window, cx),
            None => {}
        })
    }

    fn table(&self, at: usize, width: f32, window: &mut Window, cx: &mut App) -> AnyElement {
        const BESIDE: f32 = 14.0;
        let ink = self.ink;
        let cell = |at: usize, header: bool, window: &Window, cx: &App| {
            let look = Look {
                color: Some(if header {
                    ink.palette.dim()
                } else {
                    ink.palette.high()
                }),
                weight: header.then_some(FontWeight(f32::from(weight::SEMIBOLD))),
                ..Look::default()
            };
            let mut inline = Inline::default();
            for at in self.inside(at) {
                self.inline(at, &look, &mut inline, window, cx);
            }
            if header {
                let words = inline
                    .parts
                    .iter_mut()
                    .filter(|(_, look)| look.math.is_none());
                for (text, _) in words {
                    *text = text.to_uppercase().into();
                }
            }
            let text = self.text(inline, true);
            if header {
                text.spacing(tracking::PLUS_60)
            } else {
                text
            }
        };
        let in_style = |header: bool, row: Div| {
            if header {
                row.text_size(px(ink.sized(sizes::S10_5)))
                    .line_height(relative(1.5))
            } else {
                row.text_size(px(ink.sized(sizes::S13)))
                    .line_height(relative(1.45))
            }
        };
        let rows: Vec<_> = self
            .content
            .children(at)
            .map(|(row, node)| {
                let header = matches!(node.kind, Kind::TableRow { header: true });
                let cells: Vec<_> = self
                    .content
                    .children(row)
                    .map(|(at, _)| cell(at, header, window, cx))
                    .collect();
                (header, cells)
            })
            .collect();
        let columns = rows.iter().map(|(_, cells)| cells.len()).max().unwrap_or(0);
        let mut wants = vec![(0.0_f32, 0.0_f32); columns];
        for (header, cells) in &rows {
            let size = if *header { sizes::S10_5 } else { sizes::S13 };
            for (nth, text) in cells.iter().enumerate() {
                let style = gpui::TextStyleRefinement {
                    font_size: Some(px(ink.sized(size)).into()),
                    ..Default::default()
                };
                let (least, most) =
                    window.with_text_style(Some(style), |window| text.widths(window));
                let want = &mut wants[nth];
                want.0 = want.0.max(f32::from(least) + 2.0 * BESIDE);
                want.1 = want.1.max(f32::from(most) + 2.0 * BESIDE);
            }
        }
        let widths = shared(&wants, width - 2.0);
        let mut table = div().flex().flex_col().w_full();
        for (header, cells) in rows {
            let mut row = in_style(
                header,
                div()
                    .flex()
                    .w_full()
                    .border_b_1()
                    .border_color(ink.card_line()),
            );
            for (text, width) in cells.into_iter().zip(&widths) {
                let cell = div()
                    .flex_none()
                    .w(px(*width))
                    .px(px(BESIDE))
                    .py(px(if header { 9.0 } else { 10.0 }))
                    .flex()
                    .items_center();
                row = row.child(cell.child(text));
            }
            table = table.child(row);
        }
        div()
            .w_full()
            .rounded(px(8.0))
            .overflow_hidden()
            .border_1()
            .border_color(ink.card_line())
            .bg(ink.card())
            .child(table)
            .into_any_element()
    }

    fn diagram(&self, text: &SharedString, window: &mut Window, cx: &mut App) -> AnyElement {
        let ink = self.ink;
        let mut parts = Vec::new();
        let look = |color: Hsla| Look {
            color: Some(color),
            ..Look::default()
        };
        for (nth, line) in text.trim_end_matches('\n').split('\n').enumerate() {
            if nth > 0 {
                parts.push(("\n".into(), look(ink.palette.dim())));
            }
            for (range, part) in diagram::parts(line) {
                let color = match part {
                    diagram::Part::Connector => rgb(0x40_b4_78).into(),
                    diagram::Part::State => ink.palette.high(),
                    diagram::Part::Text => ink.palette.dim(),
                };
                parts.push((line[range].to_owned().into(), look(color)));
            }
        }
        let head = div()
            .flex()
            .items_center()
            .justify_between()
            .pl(px(12.0))
            .pr(px(12.0))
            .pt(px(7.0))
            .pb(px(3.0))
            .text_size(px(sizes::S9_5))
            .text_color(ink.palette.dim())
            .child(label("FLOW").spacing(tracking::PLUS_100))
            .child(ink.copy_button(text.clone(), window, cx));
        let diagram = ink.text(parts, true).wrap(Wrap::Never);
        let room = |text: Stateful<Div>| text.px(px(14.0)).pt(px(6.0)).pb(px(12.0));
        div()
            .w_full()
            .rounded(px(10.0))
            .overflow_hidden()
            .border_1()
            .border_color(ink.card_line())
            .bg(ink.card().opacity(0.55))
            .child(head)
            .child(
                wide(ink, diagram, room, window, cx)
                    .font_family(ink.mono.clone())
                    .text_size(px(sizes::S12_5))
                    .line_height(relative(1.5)),
            )
            .into_any_element()
    }
}

/// The look of a formula that can't be read, which shows as it is written.
fn unread(look: &Look) -> Look {
    Look {
        color: Some(rgb(math::UNREAD).into()),
        ..look.clone()
    }
}

/// How wide the columns of a table are, that want at least and at most this
/// much each, over `width`: as a browser shares it out.
pub fn shared(wants: &[(f32, f32)], width: f32) -> Vec<f32> {
    let least: f32 = wants.iter().map(|(least, _)| least).sum();
    let most: f32 = wants.iter().map(|(_, most)| most).sum();
    if most <= width && most > 0.0 {
        return wants.iter().map(|(_, want)| want * width / most).collect();
    }
    let part = if most > least {
        ((width - least) / (most - least)).max(0.0)
    } else {
        0.0
    };
    wants
        .iter()
        .map(|(least, most)| least + (most - least) * part)
        .collect()
}

/// How large the box of a task is.
pub const BOX: f32 = 13.0;

/// The box of a task: what Chromium draws, on any page, for one that can't be
/// ticked.
pub fn task_box(on: bool) -> Div {
    let fill = if on {
        rgba(0xc0c0_c0c9)
    } else {
        rgba(0xf6f6_f6ab)
    };
    div()
        .size(px(BOX))
        .rounded(px(2.5))
        .border_1()
        .border_color(rgba(0xbcbc_bcb0))
        .child(
            div()
                .size_full()
                .rounded(px(1.0))
                .bg(fill)
                .flex()
                .items_center()
                .justify_center()
                .text_color(rgba(0xfafa_faa2))
                .when(on, |ticked| {
                    ticked.child(icon(Icon::Check, 11.0).stroke(4.0))
                }),
        )
}

/// A part that scrolls sideways when it is wider than its place. `room` leaves
/// what is to be free around the content.
pub fn wide(
    ink: &Ink,
    content: impl IntoElement,
    room: impl FnOnce(Stateful<Div>) -> Stateful<Div>,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let kept = if let Some(wides) = &ink.wides {
        let (_, place) = ink.key();
        wides.borrow_mut().entry(place).or_default().clone()
    } else {
        let kept = window.use_keyed_state(ink.id("wide kept"), cx, |_, _| Sideways::default());
        kept.read(cx).clone()
    };
    let area = kept
        .area(ink.id("wide"))
        .w_full()
        .flex()
        .child(div().flex_none().child(content));
    kept.with_thumb(ink.id("wide thumb"), room(area), ink.palette)
        .w_full()
}

/// A block of code, with its language and a button to copy it.
pub fn code_block(
    language: &str,
    text: SharedString,
    ink: &Ink,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let name = if language.is_empty() {
        "code"
    } else {
        language
    };
    let head = div()
        .flex()
        .items_center()
        .justify_between()
        .px(px(12.0))
        .pt(px(8.0))
        .pb(px(2.0))
        .text_size(px(ink.sized(sizes::S10_5)))
        .text_color(ink.palette.dim())
        .child(label(name.to_owned()))
        .child(ink.copy_button(text.clone(), window, cx));
    let code = ink
        .text(coloured(&text, language, ink, window, cx), true)
        .wrap(Wrap::Never);
    let room = |code: Stateful<Div>| code.px(px(12.0)).pt(px(4.0)).pb(px(12.0));
    div()
        .w_full()
        .rounded(px(8.0))
        .overflow_hidden()
        .border_1()
        .border_color(ink.card_line())
        .bg(ink.card())
        .font_family(ink.mono.clone())
        .child(head)
        .child(
            wide(ink, code, room, window, cx)
                .text_size(px(ink.sized(sizes::S12_5)))
                .line_height(relative(1.6)),
        )
        .into_any_element()
}
