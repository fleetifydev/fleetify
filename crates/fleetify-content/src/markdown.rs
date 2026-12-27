//! Markdown as a tree to draw: CommonMark with GitHub's tables, task lists,
//! strikethrough, footnotes and bare links, and TeX math.

use std::collections::HashMap;

use markdown::mdast::{self, AlignKind};
use markdown::{to_mdast, Constructs, ParseOptions};

use crate::depth::is_too_deep;
use crate::diagram;
use crate::links::{image_source, link_target, ImagePolicy, ImageSource, LinkTarget};
use crate::tables;

/// A parsed text. Its nodes stand in the order they are read in, each before
/// what it holds.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Content {
    pub nodes: Vec<ContentNode>,
}

/// One node of a [`Content`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContentNode {
    pub kind: Kind,
    /// How many of the nodes that follow are inside this one.
    pub inside: usize,
}

/// How a table's cell is aligned.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum), uniffi(name = "CellAlign"))]
pub enum Align {
    #[default]
    Start,
    Left,
    Center,
    Right,
}

/// What a node is.
///
/// A quote, a list item and the text itself hold blocks, and may hold inline
/// nodes beside them, as a list with no blank lines does: those are drawn as a
/// paragraph with no space around it.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(
    feature = "uniffi",
    derive(uniffi::Enum),
    uniffi(name = "MarkdownKind")
)]
pub enum Kind {
    Paragraph,
    Heading {
        level: u8,
    },
    Quote,
    /// A list, numbered from `start`, or with bullets.
    List {
        start: Option<u32>,
    },
    /// A list's item, with a box before its text when it is a task.
    ListItem {
        checked: Option<bool>,
    },
    CodeBlock {
        /// Empty when it names none.
        language: String,
        text: String,
        /// Whether it is a diagram rather than code ([`diagram::parts`]).
        diagram: bool,
    },
    /// A table. It holds rows, and those cells.
    Table,
    TableRow {
        header: bool,
    },
    TableCell {
        align: Align,
    },
    Rule,
    /// Math, in TeX: a block of its own, or part of a line.
    Math {
        tex: String,
        block: bool,
    },
    /// Text to draw as it is: the spaces and line ends that don't show are
    /// taken out.
    Text(String),
    Emphasis,
    Strong,
    Strikethrough,
    Superscript,
    Code(String),
    /// A line's end the writer asked for.
    Break,
    Link {
        target: LinkTarget,
        title: Option<String>,
    },
    Image {
        source: ImageSource,
        description: String,
        title: Option<String>,
    },
}

/// What is read as markdown.
pub(crate) fn parse_options() -> ParseOptions {
    ParseOptions {
        constructs: Constructs {
            math_flow: true,
            math_text: true,
            ..Constructs::gfm()
        },
        ..ParseOptions::gfm()
    }
}

impl Content {
    /// Parses `text`. Its images follow `images`. A text that nests deeper
    /// than anyone writes is shown as it is.
    pub fn parse(text: &str, images: ImagePolicy) -> Self {
        if is_too_deep(text) {
            return Self::plain(text);
        }
        let options = parse_options();
        // Only MDX, which is off, has text that doesn't parse.
        let parse = |text: &str| match to_mdast(text, &options) {
            Ok(mdast::Node::Root(root)) => root.children,
            _ => Vec::new(),
        };
        let root = tables::parse_with_rows(text, parse);
        let mut definitions = Definitions::default();
        definitions.collect(&root);
        let mut builder = Builder {
            nodes: Vec::new(),
            images,
            definitions,
            notes: Vec::new(),
            line: Line::Start,
            joins: None,
        };
        builder.blocks(&root);
        builder.notes();
        builder.end_line();
        Self {
            nodes: builder.nodes,
        }
    }

    /// `text` with its lines, and nothing in it read as markdown.
    fn plain(text: &str) -> Self {
        let mut builder = Builder {
            nodes: Vec::new(),
            images: ImagePolicy::default(),
            definitions: Definitions::default(),
            notes: Vec::new(),
            line: Line::Start,
            joins: None,
        };
        builder.block(Kind::Paragraph, |this| {
            for (nth, line) in text.trim().lines().enumerate() {
                if nth > 0 {
                    this.end_line();
                    this.node(Kind::Break, |_| {});
                }
                this.text(line);
            }
        });
        Self {
            nodes: builder.nodes,
        }
    }

    /// The blocks that footnotes lead to, by their place in [`Content::nodes`],
    /// each with the name of an [anchor](LinkTarget::Anchor): the notes, and what
    /// refers to them.
    pub fn notes(&self) -> Vec<(usize, String)> {
        const NOTE: &str = "user-content-fn-";
        const REFERENCE: &str = "user-content-fnref-";
        let mut notes: Vec<(usize, String)> = Vec::new();
        let mut counts: HashMap<&str, usize> = HashMap::new();
        // The blocks that hold the node, and where each ends.
        let mut around: Vec<(usize, usize)> = Vec::new();
        for (at, node) in self.nodes.iter().enumerate() {
            around.retain(|(_, end)| at < *end);
            match &node.kind {
                Kind::Paragraph | Kind::Heading { .. } | Kind::ListItem { .. } | Kind::Table => {
                    around.push((at, at + 1 + node.inside));
                }
                Kind::Link {
                    target: LinkTarget::Anchor(name),
                    ..
                } => {
                    if let Some(id) = name.strip_prefix(REFERENCE) {
                        let is_item =
                            |at: usize| matches!(self.nodes[at].kind, Kind::ListItem { .. });
                        let item = around.iter().rev().find(|(at, _)| is_item(*at));
                        // Its other arrows have a number at the end.
                        let known = |item: usize| notes.iter().any(|(at, _)| *at == item);
                        if let Some((item, _)) = item.filter(|(item, _)| !known(*item)) {
                            notes.push((*item, format!("{NOTE}{id}")));
                        }
                    } else if let Some(id) = name.strip_prefix(NOTE) {
                        let count = counts.entry(id).or_default();
                        *count += 1;
                        if let Some((block, _)) = around.last() {
                            let nth = if *count > 1 {
                                format!("-{count}")
                            } else {
                                String::new()
                            };
                            notes.push((*block, format!("{REFERENCE}{id}{nth}")));
                        }
                    }
                }
                _ => {}
            }
        }
        notes
    }

    /// The nodes at the top, each with its place in [`Content::nodes`].
    pub fn blocks(&self) -> Children<'_> {
        Children {
            nodes: &self.nodes,
            next: 0,
            end: self.nodes.len(),
        }
    }

    /// The nodes right inside the one at `at`.
    pub fn children(&self, at: usize) -> Children<'_> {
        let inside = self.nodes.get(at).map_or(0, |node| node.inside);
        Children {
            nodes: &self.nodes,
            next: at + 1,
            end: at + 1 + inside,
        }
    }
}

/// The nodes of one level.
#[derive(Debug, Clone)]
pub struct Children<'a> {
    nodes: &'a [ContentNode],
    next: usize,
    end: usize,
}

impl<'a> Iterator for Children<'a> {
    type Item = (usize, &'a ContentNode);

    fn next(&mut self) -> Option<Self::Item> {
        if self.next >= self.end {
            return None;
        }
        let at = self.next;
        let node = self.nodes.get(at)?;
        self.next += node.inside + 1;
        Some((at, node))
    }
}

/// What a text's references stand for, the first of each name.
#[derive(Default)]
struct Definitions<'a> {
    links: HashMap<String, &'a mdast::Definition>,
    notes: HashMap<String, &'a mdast::FootnoteDefinition>,
}

impl<'a> Definitions<'a> {
    fn collect(&mut self, nodes: &'a [mdast::Node]) {
        for node in nodes {
            match node {
                mdast::Node::Definition(link) => {
                    self.links.entry(name(&link.identifier)).or_insert(link);
                }
                mdast::Node::FootnoteDefinition(note) => {
                    self.notes.entry(name(&note.identifier)).or_insert(note);
                }
                _ => {}
            }
            self.collect(node.children().map_or(&[], Vec::as_slice));
        }
    }
}

/// A reference's name, whichever case it is written in.
fn name(identifier: &str) -> String {
    identifier.to_uppercase()
}

/// Where the text being written stands on its line, which decides whether a
/// space shows.
#[derive(Clone, Copy, PartialEq)]
enum Line {
    /// At its start: a space doesn't show.
    Start,
    /// After something other than a space.
    Text,
    /// After a space, the last of the text node at this place: another one
    /// doesn't show, nor does this one if the line ends here.
    Space(usize),
}

struct Builder<'a> {
    nodes: Vec<ContentNode>,
    images: ImagePolicy,
    definitions: Definitions<'a>,
    /// The footnotes referred to so far, and how often each was.
    notes: Vec<(String, usize)>,
    line: Line,
    /// The text node that text added now would directly follow.
    joins: Option<usize>,
}

impl<'a> Builder<'a> {
    /// Adds a node with what `inside` adds in it.
    fn node(&mut self, kind: Kind, inside: impl FnOnce(&mut Self)) {
        let at = self.nodes.len();
        self.nodes.push(ContentNode { kind, inside: 0 });
        self.joins = None;
        inside(self);
        self.joins = None;
        self.nodes[at].inside = self.nodes.len() - at - 1;
    }

    /// Adds a block, which starts on a line of its own and ends it.
    fn block(&mut self, kind: Kind, inside: impl FnOnce(&mut Self)) {
        self.end_line();
        self.node(kind, |this| {
            inside(this);
            this.end_line();
        });
    }

    /// Adds something on the line that isn't text.
    fn inline(&mut self, kind: Kind) {
        self.node(kind, |_| {});
        self.line = Line::Text;
    }

    /// What shows of `text` in the node at `at`: of the spaces and line ends in
    /// a row one space, and none at the line's start.
    fn shown(&mut self, text: &str, at: usize) -> String {
        let mut shown = String::with_capacity(text.len());
        for c in text.chars() {
            if !matches!(c, ' ' | '\t' | '\n' | '\r') {
                shown.push(c);
                self.line = Line::Text;
            } else if self.line == Line::Text {
                shown.push(' ');
                self.line = Line::Space(at);
            }
        }
        shown
    }

    fn code(&mut self, code: &str) {
        // A line end beside a backtick is no part of the code. The parser
        // leaves it in.
        let ends = |c: char| matches!(c, ' ' | '\n');
        let inner = code.strip_prefix(ends).and_then(|c| c.strip_suffix(ends));
        let code = match inner {
            Some(inner) if code.starts_with('\n') || code.ends_with('\n') => inner,
            _ => code,
        };
        let shown = self.shown(code, self.nodes.len());
        // Its frame shows even when it is empty.
        if shown.is_empty() {
            self.line = Line::Text;
        }
        self.node(Kind::Code(shown), |_| {});
    }

    fn text(&mut self, text: &str) {
        // Text that follows text joins it.
        let at = self.joins.unwrap_or(self.nodes.len());
        let shown = self.shown(text, at);
        if shown.is_empty() {
            return;
        }
        match self.nodes.get_mut(at).map(|node| &mut node.kind) {
            Some(Kind::Text(before)) => before.push_str(&shown),
            _ => self.node(Kind::Text(shown), |_| {}),
        }
        self.joins = Some(at);
    }

    /// Ends the line, and takes the space off its end.
    fn end_line(&mut self) {
        self.joins = None;
        let Line::Space(at) = std::mem::replace(&mut self.line, Line::Start) else {
            return;
        };
        let kind = &mut self.nodes[at].kind;
        if let Kind::Text(text) | Kind::Code(text) = kind {
            text.pop();
        }
        if matches!(kind, Kind::Text(text) if text.is_empty()) {
            self.nodes.remove(at);
            for (before, node) in self.nodes[..at].iter_mut().enumerate() {
                if before + node.inside >= at {
                    node.inside -= 1;
                }
            }
        }
    }

    fn all(&mut self, nodes: &'a [mdast::Node]) {
        for node in nodes {
            self.one(node);
        }
    }

    /// Adds blocks. HTML among them runs on from what is beside it, a space
    /// apart.
    fn blocks(&mut self, nodes: &'a [mdast::Node]) {
        for node in nodes {
            self.block_node(node);
        }
    }

    fn block_node(&mut self, node: &'a mdast::Node) {
        if let mdast::Node::Html(html) = node {
            self.text(" ");
            self.text(&html.value);
            self.text(" ");
        } else {
            self.one(node);
        }
    }

    fn one(&mut self, node: &'a mdast::Node) {
        use mdast::Node;
        match node {
            Node::Paragraph(p) => self.block(Kind::Paragraph, |this| this.all(&p.children)),
            Node::Heading(h) => {
                self.block(Kind::Heading { level: h.depth }, |this| {
                    this.all(&h.children);
                });
            }
            Node::Blockquote(q) => self.block(Kind::Quote, |this| this.blocks(&q.children)),
            Node::List(list) => self.list(list),
            Node::Code(code) => self.code_block(code),
            Node::Table(table) => self.table(table),
            Node::ThematicBreak(_) => self.block(Kind::Rule, |_| {}),
            Node::Math(math) => self.math_block(&math.value),
            Node::Text(text) => self.text(&text.value),
            // HTML shows as it is written.
            Node::Html(html) => self.text(&html.value),
            Node::Emphasis(e) => self.node(Kind::Emphasis, |this| this.all(&e.children)),
            Node::Strong(s) => self.node(Kind::Strong, |this| this.all(&s.children)),
            Node::Delete(d) => {
                self.node(Kind::Strikethrough, |this| this.all(&d.children));
            }
            Node::InlineCode(code) => self.code(&code.value),
            Node::InlineMath(math) => self.inline(Kind::Math {
                tex: math.value.clone(),
                block: false,
            }),
            Node::Break(_) => {
                self.end_line();
                self.node(Kind::Break, |_| {});
            }
            Node::Link(link) => self.link(&link.url, link.title.as_ref(), &link.children),
            Node::LinkReference(link) => {
                match self.definitions.links.get(&name(&link.identifier)) {
                    Some(to) => self.link(&to.url, to.title.as_ref(), &link.children),
                    None => self.all(&link.children),
                }
            }
            Node::Image(image) => self.image(&image.url, &image.alt, image.title.as_ref()),
            Node::ImageReference(image) => {
                match self.definitions.links.get(&name(&image.identifier)) {
                    Some(to) => self.image(&to.url, &image.alt, to.title.as_ref()),
                    None => self.text(&image.alt),
                }
            }
            Node::FootnoteReference(note) => self.note_reference(&note.identifier),
            // Shown where they are referred to.
            Node::Definition(_) | Node::FootnoteDefinition(_) => {}
            // What the lists and tables above hold, and what is never parsed.
            _ => {}
        }
    }

    fn link(&mut self, url: &str, title: Option<&String>, children: &'a [mdast::Node]) {
        let kind = Kind::Link {
            target: link_target(url),
            title: title.cloned(),
        };
        self.node(kind, |this| this.all(children));
    }

    fn image(&mut self, url: &str, description: &str, title: Option<&String>) {
        let source = image_source(url, self.images);
        if source == ImageSource::Description && description.is_empty() {
            return;
        }
        self.inline(Kind::Image {
            source,
            description: description.to_owned(),
            title: title.cloned(),
        });
    }

    fn list(&mut self, list: &'a mdast::List) {
        let items = || {
            list.children.iter().filter_map(|node| match node {
                mdast::Node::ListItem(item) => Some(item),
                _ => None,
            })
        };
        // One blank line between its items, or inside one, spaces them all.
        let loose = list.spread || items().any(|item| item.spread);
        let start = list.ordered.then(|| list.start.unwrap_or(1));
        self.block(Kind::List { start }, |this| {
            for item in items() {
                let checked = item.checked;
                this.block(Kind::ListItem { checked }, |this| {
                    for node in &item.children {
                        match node {
                            mdast::Node::Paragraph(p) if !loose => this.all(&p.children),
                            node => this.block_node(node),
                        }
                    }
                });
            }
        });
    }

    fn code_block(&mut self, code: &mdast::Code) {
        let language = code.lang.as_deref().unwrap_or_default();
        let language = language.split_whitespace().next().unwrap_or_default();
        if language == "math" {
            return self.math_block(&code.value);
        }
        let kind = Kind::CodeBlock {
            language: language.to_owned(),
            text: code.value.clone(),
            diagram: diagram::is_diagram(language, &code.value),
        };
        self.block(kind, |_| {});
    }

    fn math_block(&mut self, tex: &str) {
        let tex = tex.to_owned();
        self.block(Kind::Math { tex, block: true }, |_| {});
    }

    fn table(&mut self, table: &'a mdast::Table) {
        let rows = table.children.iter().filter_map(|node| match node {
            mdast::Node::TableRow(row) => Some(row),
            _ => None,
        });
        self.block(Kind::Table, |this| {
            for (nth, row) in rows.enumerate() {
                let header = nth == 0;
                this.block(Kind::TableRow { header }, |this| {
                    // A row has as many cells as the table has columns.
                    for (nth, align) in table.align.iter().enumerate() {
                        let align = match align {
                            AlignKind::Left => Align::Left,
                            AlignKind::Right => Align::Right,
                            AlignKind::Center => Align::Center,
                            AlignKind::None => Align::Start,
                        };
                        let cell = row.children.get(nth).and_then(mdast::Node::children);
                        this.block(Kind::TableCell { align }, |this| {
                            this.all(cell.map_or(&[], Vec::as_slice));
                        });
                    }
                });
            }
        });
    }

    /// The number of a footnote, where the text refers to it.
    fn note_reference(&mut self, identifier: &str) {
        let id = name(identifier);
        let at = match self.notes.iter().position(|(known, _)| *known == id) {
            Some(at) => at,
            None => {
                self.notes.push((id, 0));
                self.notes.len() - 1
            }
        };
        self.notes[at].1 += 1;
        let target = LinkTarget::Anchor(format!("user-content-fn-{}", note_id(identifier)));
        let title = None;
        self.node(Kind::Superscript, |this| {
            this.node(Kind::Link { target, title }, |this| {
                this.text(&(at + 1).to_string());
            });
        });
    }

    /// The footnotes the text refers to, under a heading at its end. A note
    /// may refer to another, which then follows.
    fn notes(&mut self) {
        let defined = |this: &Self, at: usize| {
            let (id, count) = this.notes.get(at)?;
            Some((*this.definitions.notes.get(id)?, *count))
        };
        if !(0..self.notes.len()).any(|at| defined(self, at).is_some()) {
            return;
        }
        self.block(Kind::Heading { level: 2 }, |this| this.text("Footnotes"));
        self.block(Kind::List { start: Some(1) }, |this| {
            let mut at = 0;
            while at < this.notes.len() {
                if let Some((note, count)) = defined(this, at) {
                    this.note(note, count);
                }
                at += 1;
            }
        });
    }

    fn note(&mut self, note: &'a mdast::FootnoteDefinition, count: usize) {
        self.block(Kind::ListItem { checked: None }, |this| {
            match note.children.split_last() {
                Some((mdast::Node::Paragraph(last), before)) => {
                    this.blocks(before);
                    this.block(Kind::Paragraph, |this| {
                        this.all(&last.children);
                        this.text(" ");
                        this.back_references(&note.identifier, count);
                    });
                }
                _ => {
                    this.blocks(&note.children);
                    this.back_references(&note.identifier, count);
                }
            }
        });
    }

    /// The arrows from a footnote back to each place that refers to it.
    fn back_references(&mut self, identifier: &str, count: usize) {
        for nth in 1..=count {
            let mut id = format!("user-content-fnref-{}", note_id(identifier));
            if nth > 1 {
                id.push_str(&format!("-{nth}"));
                self.text(" ");
            }
            let target = LinkTarget::Anchor(id);
            self.node(
                Kind::Link {
                    target,
                    title: None,
                },
                |this| {
                    this.text("↩");
                    if nth > 1 {
                        this.node(Kind::Superscript, |this| this.text(&nth.to_string()));
                    }
                },
            );
        }
    }
}

fn note_id(identifier: &str) -> String {
    name(identifier).to_lowercase()
}
