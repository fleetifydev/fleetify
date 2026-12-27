//! A plugin's README and changelog, in markdown (`detail/markdown-image.tsx`).
//! They have the look that today's page gives them: all of one size and colour,
//! with no space between the parts. Whoever makes a plugin writes them, so a
//! link leads only to the web, and a picture is loaded apart from the app.

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use fleetify_content::links::{ImagePolicy, ImageSource, LinkTarget};
use fleetify_content::markdown::{Align, Content, Kind};
use fleetify_desktop::pictures;
use gpui::{
    div, img, prelude::*, px, relative, AnyElement, App, Context, Div, ElementId, FontWeight,
    Image, SharedString, Stateful, TextStyleRefinement, Window,
};
use tokio::runtime::Handle;

use super::detail::DetailPage;
use super::kit::{button, edge, words, Skin};
use crate::assets::mono;
use crate::chat::markdown::{shared, task_box, BOX};
use crate::theme::{hsla, Palette};
use crate::ui::picture::{plugin_picture, plugin_picture_at};
use crate::ui::rich::{rich, Look, Rich, Wrap};
use crate::ui::scroll::Sideways;
use crate::ui::selection::Texts;
use crate::ui::text::paragraph;
use crate::ui::tooltip::titled;

/// How large the text is.
const SIZE: f32 = 13.0;

/// `text` as a tree. Pictures of a few well-known hosts load by themselves.
pub fn read(text: &str) -> Content {
    Content::parse(text, ImagePolicy::KnownHosts)
}

/// The pictures of a page's texts, by their address.
pub struct Pictures {
    runtime: Handle,
    all: HashMap<String, Loaded>,
}

enum Loaded {
    Underway,
    Here(Arc<Image>),
    /// There is none, or none that can be shown.
    Missing,
}

impl Pictures {
    pub fn new(runtime: Handle) -> Self {
        Self {
            runtime,
            all: HashMap::new(),
        }
    }

    /// Loads those of a text that nobody has to be asked about.
    pub fn load_known(&mut self, text: &Content, cx: &mut Context<DetailPage>) {
        for node in &text.nodes {
            if let Kind::Image {
                source: ImageSource::Load(address),
                ..
            } = &node.kind
            {
                self.load(address, cx);
            }
        }
    }

    pub fn load(&mut self, address: &str, cx: &mut Context<DetailPage>) {
        if self.all.contains_key(address) {
            return;
        }
        let address = address.to_owned();
        if !address.starts_with("https:") {
            let picture = plugin_picture_at(&address).map_or(Loaded::Missing, Loaded::Here);
            self.all.insert(address, picture);
            return;
        }
        self.all.insert(address.clone(), Loaded::Underway);
        let asked = address.clone();
        let fetched = self.runtime.spawn(async move {
            let picture = pictures::fetch(&asked).await;
            // The address may say who the user is.
            let picture = picture.inspect_err(|why| {
                tracing::debug!(why = why.reason(), "a plugin's picture didn't load");
            });
            let picture = picture.ok()?;
            // Looking through a long GIF takes a moment.
            let read = move || plugin_picture(&picture.kind, picture.bytes);
            tokio::task::spawn_blocking(read).await.ok().flatten()
        });
        cx.spawn(async move |this, cx| {
            let picture = fetched.await.ok().flatten();
            let _ = this.update(cx, |this, cx| {
                let picture = picture.map_or(Loaded::Missing, Loaded::Here);
                this.pictures.all.insert(address, picture);
                cx.notify();
            });
        })
        .detach();
    }

    /// Lets go of what GPUI made of them.
    pub fn forget(&mut self, cx: &mut App) {
        for (_, picture) in self.all.drain() {
            if let Loaded::Here(picture) = picture {
                picture.remove_asset(cx);
            }
        }
    }
}

/// What a page's texts are drawn with.
pub struct Paper<'a> {
    pub pictures: &'a Pictures,
    pub palette: Palette,
    /// How wide they are.
    pub width: f32,
    /// How high a line is, as part of its size.
    pub leading: f32,
    /// The texts of the page, to select them.
    pub texts: &'a Texts,
    /// How many of them were drawn, which is where the next is among them.
    pub drawn: &'a Cell<u64>,
}

/// `text` on `paper`. `name` is no other text's on the page.
pub fn prose(
    name: impl Into<ElementId>,
    text: &Content,
    paper: &Paper,
    window: &mut Window,
    cx: &mut Context<DetailPage>,
) -> Stateful<Div> {
    let name = name.into();
    let writer = Writer {
        text,
        pictures: paper.pictures,
        palette: paper.palette,
        texts: paper.texts,
        drawn: paper.drawn,
        mono: mono(cx),
    };
    let top: Vec<_> = text.blocks().map(|(at, _)| at).collect();
    let blocks = window.with_id(name.clone(), |window| {
        writer.blocks(&top, paper.width, window, cx)
    });
    div()
        .id(name)
        .w_full()
        .text_size(px(SIZE))
        .line_height(relative(paper.leading))
        .text_color(paper.palette.med())
        .children(blocks)
}

struct Writer<'a> {
    text: &'a Content,
    pictures: &'a Pictures,
    palette: Palette,
    texts: &'a Texts,
    drawn: &'a Cell<u64>,
    mono: SharedString,
}

/// Text in a line, with where its links go.
#[derive(Default)]
struct Line {
    parts: Vec<(SharedString, Look)>,
    links: Vec<LinkTarget>,
}

impl Line {
    fn put(&mut self, text: impl Into<SharedString>, look: &Look, link: Option<&LinkTarget>) {
        let link = link.map(|link| {
            if self.links.last() != Some(link) {
                self.links.push(link.clone());
            }
            self.links.len() - 1
        });
        let look = Look {
            link,
            ..look.clone()
        };
        self.parts.push((text.into(), look));
    }

    fn add(&mut self, more: Self) {
        let before = self.links.len();
        self.links.extend(more.links);
        let parts = more.parts.into_iter().map(|(text, look)| {
            let link = look.link.map(|nth| before + nth);
            (text, Look { link, ..look })
        });
        self.parts.extend(parts);
    }

    /// Whether it is only the space between two pictures.
    fn is_blank(&self) -> bool {
        self.parts.iter().all(|(text, _)| text.trim().is_empty())
    }

    /// Without the spaces at its ends, where a picture was next to it.
    fn trimmed(mut self) -> Self {
        if let Some((first, _)) = self.parts.first_mut() {
            *first = first.trim_start().to_owned().into();
        }
        if let Some((last, _)) = self.parts.last_mut() {
            *last = last.trim_end().to_owned().into();
        }
        self
    }

    fn show(self) -> Rich {
        let text = rich(self.parts);
        if self.links.is_empty() {
            return text;
        }
        let links = Rc::new(self.links);
        text.on_link(move |nth, _, cx| follow(links.get(nth), cx))
            .without_underlines()
    }
}

/// Goes where a link leads: only out of the app, as the files that it could
/// name are none of the user's.
fn follow(link: Option<&LinkTarget>, cx: &App) {
    if let Some(LinkTarget::External(address)) = link {
        cx.open_url(address);
    }
}

/// A piece of a paragraph.
enum Piece {
    Text(Line),
    /// The node that is one, and the link that it is in.
    Picture(usize, Option<LinkTarget>),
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

impl Writer<'_> {
    fn inside(&self, at: usize) -> Vec<usize> {
        self.text.children(at).map(|(at, _)| at).collect()
    }

    /// Lets the user select `text`, after those that were drawn before it.
    fn selectable(&self, text: Rich) -> Rich {
        let nth = self.drawn.replace(self.drawn.get() + 1);
        let wash = hsla(self.palette.theme.color.selection.soft);
        text.selectable(self.texts, (0, nth), wash)
    }

    /// The first of `nodes` that stand in a line.
    fn inline_part(&self, nodes: &[usize]) -> usize {
        let kinds = nodes.iter().map(|at| &self.text.nodes[*at].kind);
        kinds.take_while(|kind| is_inline(kind)).count()
    }

    fn blocks(
        &self,
        nodes: &[usize],
        width: f32,
        window: &mut Window,
        cx: &mut Context<DetailPage>,
    ) -> Vec<AnyElement> {
        let mut blocks = Vec::new();
        let mut rest = nodes;
        while let Some((&first, others)) = rest.split_first() {
            let inline = self.inline_part(rest);
            if inline > 0 {
                blocks.push(self.paragraph(&rest[..inline], width, window, cx));
                rest = &rest[inline..];
                continue;
            }
            blocks.extend(self.block(first, width, window, cx));
            rest = others;
        }
        blocks
    }

    fn block(
        &self,
        at: usize,
        width: f32,
        window: &mut Window,
        cx: &mut Context<DetailPage>,
    ) -> Vec<AnyElement> {
        match &self.text.nodes[at].kind {
            Kind::Paragraph | Kind::Heading { .. } => {
                vec![self.paragraph(&self.inside(at), width, window, cx)]
            }
            Kind::Quote | Kind::List { .. } | Kind::ListItem { checked: None } => {
                self.blocks(&self.inside(at), width, window, cx)
            }
            Kind::ListItem { checked: Some(on) } => {
                let mut nodes = self.inside(at);
                let text = self.leading_text(&mut nodes);
                let mut blocks = vec![self.task(*on, &text, width, window, cx)];
                blocks.extend(self.blocks(&nodes, width, window, cx));
                blocks
            }
            Kind::CodeBlock { text, .. } => {
                let text = text.strip_suffix('\n').unwrap_or(text);
                vec![self.code(at, text.to_owned(), window, cx)]
            }
            Kind::Math { tex, .. } => vec![self.code(at, format!("$$\n{tex}\n$$"), window, cx)],
            Kind::Table => vec![self.table(at, width, window, cx)],
            Kind::Rule => {
                let line = div().w_full().h(px(1.0)).bg(edge(self.palette));
                vec![line.into_any_element()]
            }
            _ => Vec::new(),
        }
    }

    /// Takes the text that an item starts with, in a paragraph or not.
    fn leading_text(&self, nodes: &mut Vec<usize>) -> Vec<usize> {
        if let Some(&first) = nodes.first() {
            if self.text.nodes[first].kind == Kind::Paragraph {
                nodes.remove(0);
                return self.inside(first);
            }
        }
        nodes.drain(..self.inline_part(nodes)).collect()
    }

    fn task(
        &self,
        on: bool,
        text: &[usize],
        width: f32,
        window: &mut Window,
        cx: &mut Context<DetailPage>,
    ) -> AnyElement {
        const BESIDE: f32 = 3.5;
        let text = self.paragraph(text, width - BOX - BESIDE, window, cx);
        div()
            .relative()
            .w_full()
            .pl(px(BOX + BESIDE))
            .child(task_box(on).absolute().top(px(1.0)).left_0())
            .child(text)
            .into_any_element()
    }

    /// Code as it is written. What is wider than the page scrolls sideways.
    fn code(
        &self,
        at: usize,
        text: String,
        window: &mut Window,
        cx: &mut Context<DetailPage>,
    ) -> AnyElement {
        let look = Look {
            family: Some(self.mono.clone()),
            ..Look::default()
        };
        let text = rich(vec![(text.into(), look)]).wrap(Wrap::Never);
        self.wide(at, self.selectable(text), window, cx)
    }

    fn wide(
        &self,
        at: usize,
        content: impl IntoElement,
        window: &mut Window,
        cx: &mut Context<DetailPage>,
    ) -> AnyElement {
        let kept = window.use_keyed_state(("wide kept", at), cx, |_, _| Sideways::default());
        let kept = kept.read(cx).clone();
        let area = kept
            .area(("wide", at))
            .w_full()
            .flex()
            .child(div().flex_none().child(content));
        kept.with_thumb(("wide thumb", at), area, self.palette)
            .w_full()
            .into_any_element()
    }

    /// Text over `width`. A picture in it has a line of its own.
    fn paragraph(
        &self,
        nodes: &[usize],
        width: f32,
        window: &mut Window,
        cx: &mut Context<DetailPage>,
    ) -> AnyElement {
        let mut pieces = Vec::new();
        for at in nodes {
            self.gather(*at, &Look::default(), None, &mut pieces);
        }
        let mut body = div().flex().flex_col().items_start().w_full();
        for piece in pieces {
            body = match piece {
                Piece::Text(line) if line.is_blank() => body,
                Piece::Text(line) => {
                    body.child(self.selectable(line.trimmed().show()).within(px(width)))
                }
                Piece::Picture(at, link) => body.children(self.picture(at, link, window, cx)),
            };
        }
        body.into_any_element()
    }

    /// Adds what a node in a line shows to `pieces`.
    fn gather(&self, at: usize, look: &Look, link: Option<&LinkTarget>, pieces: &mut Vec<Piece>) {
        let kind = &self.text.nodes[at].kind;
        let is_picture = |source: &ImageSource| *source != ImageSource::Description;
        if matches!(kind, Kind::Image { source, .. } if is_picture(source)) {
            return pieces.push(Piece::Picture(at, link.cloned()));
        }
        let mut put = |text: String, look: &Look| {
            if !matches!(pieces.last(), Some(Piece::Text(_))) {
                pieces.push(Piece::Text(Line::default()));
            }
            if let Some(Piece::Text(line)) = pieces.last_mut() {
                line.put(text, look, link);
            }
        };
        let look = look.clone();
        let (look, link) = match kind {
            Kind::Text(text) => return put(text.clone(), &look),
            Kind::Break => return put("\n".into(), &look),
            Kind::Math { tex, .. } => return put(format!("${tex}$"), &look),
            Kind::Image { description, .. } => return put(description.clone(), &look),
            Kind::Code(text) => {
                let family = Some(self.mono.clone());
                return put(text.clone(), &Look { family, ..look });
            }
            Kind::Emphasis => {
                let italic = true;
                (Look { italic, ..look }, link)
            }
            Kind::Strong => {
                let weight = Some(FontWeight::BOLD);
                (Look { weight, ..look }, link)
            }
            Kind::Strikethrough => {
                let struck = true;
                (Look { struck, ..look }, link)
            }
            Kind::Superscript => {
                let scale = Some(0.75);
                let raised = 0.5;
                let look = Look {
                    scale,
                    raised,
                    ..look
                };
                (look, link)
            }
            Kind::Link { target, .. } => (look, Some(target)),
            _ => return,
        };
        for at in self.inside(at) {
            self.gather(at, &look, link, pieces);
        }
    }

    /// A picture: itself, what it is of, or a button that loads it.
    fn picture(
        &self,
        at: usize,
        link: Option<LinkTarget>,
        window: &mut Window,
        cx: &mut Context<DetailPage>,
    ) -> Option<AnyElement> {
        let Kind::Image {
            source,
            description,
            title,
        } = &self.text.nodes[at].kind
        else {
            return None;
        };
        let (ImageSource::Load(address) | ImageSource::Ask { url: address, .. }) = source else {
            return None;
        };
        let instead = description.clone();
        let instead = move || paragraph(instead.clone()).into_any_element();
        let picture = match (self.pictures.all.get(address), source) {
            (None, ImageSource::Ask { host, .. }) => {
                let button = self.asks(at, address, host, description, window, cx);
                return Some(button);
            }
            (None | Some(Loaded::Underway), _) => return None,
            (Some(Loaded::Missing), _) => instead(),
            (Some(Loaded::Here(picture)), _) => img(picture.clone())
                .max_w_full()
                .with_fallback(instead)
                .into_any_element(),
        };
        let shown = div().id(("picture", at)).max_w_full().child(picture);
        let shown = match title {
            Some(title) if !title.is_empty() => titled(shown, title.clone()),
            _ => shown,
        };
        let shown = match link {
            Some(link) => shown
                .cursor_pointer()
                .on_click(move |_, _, cx| follow(Some(&link), cx)),
            None => shown,
        };
        Some(shown.into_any_element())
    }

    /// The button that loads a picture of a host that isn't known: that host
    /// learns then that the user looks at this.
    fn asks(
        &self,
        at: usize,
        address: &str,
        host: &str,
        description: &str,
        window: &mut Window,
        cx: &mut Context<DetailPage>,
    ) -> AnyElement {
        let (palette, text) = (self.palette, format!("Load image from {host}"));
        let skin = Skin::still(palette.srf(), Some(palette.med()), Some(edge(palette)), 6.0);
        let place = ElementId::from(("picture", at));
        let button = window.with_id(place.clone(), |window| {
            button(text.clone(), skin, true, window, cx)
        });
        let button = button.py(px(3.0)).px(px(9.0));
        let button = words(button, text, 12.0, FontWeight::NORMAL);
        let button = if description.is_empty() {
            button
        } else {
            titled(button, description.to_owned())
        };
        let address = address.to_owned();
        let button = button.on_click(cx.listener(move |this, _, _, cx| {
            this.pictures.load(&address, cx);
            cx.notify();
        }));
        div().id(place).child(button).into_any_element()
    }

    /// A table without lines, its columns as wide as what is in them.
    fn table(
        &self,
        at: usize,
        width: f32,
        window: &mut Window,
        cx: &mut Context<DetailPage>,
    ) -> AnyElement {
        let rows: Vec<_> = self
            .text
            .children(at)
            .map(|(row, _)| self.row(row))
            .collect();
        let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
        let mut wants = vec![(0.0_f32, 0.0_f32); columns];
        let style = TextStyleRefinement {
            font_size: Some(px(SIZE).into()),
            ..TextStyleRefinement::default()
        };
        // How wide each text is on one line.
        let mut whole = Vec::new();
        window.with_text_style(Some(style), |window| {
            for (nth, (_, text)) in rows.iter().flat_map(|row| row.iter().enumerate()) {
                let (least, most) = text.widths(window);
                let (least, most) = (f32::from(least).ceil(), f32::from(most).ceil());
                let want = &mut wants[nth];
                *want = (want.0.max(least), want.1.max(most));
                whole.push(most);
            }
        });
        let mut whole = whole.into_iter();
        let most: f32 = wants.iter().map(|(_, most)| most).sum();
        let widths = if most > width {
            shared(&wants, width)
        } else {
            wants.into_iter().map(|(_, most)| most).collect()
        };
        let rows = rows.into_iter().map(|cells| {
            let cells = cells.into_iter().zip(&widths);
            let whole = whole.by_ref();
            let cells: Vec<_> = cells.zip(whole).collect();
            let cells = cells.into_iter().map(|(((align, text), width), whole)| {
                let cell = div().flex().flex_none().items_center().w(px(*width));
                let cell = match align {
                    Align::Start | Align::Left => cell,
                    Align::Center => cell.justify_center(),
                    Align::Right => cell.justify_end(),
                };
                cell.child(text.within(px(width.min(whole))))
            });
            div().flex().children(cells)
        });
        let table = div().flex().flex_col().children(rows);
        if widths.iter().sum::<f32>() > width {
            return self.wide(at, table, window, cx);
        }
        table.into_any_element()
    }

    fn row(&self, at: usize) -> Vec<(Align, Rich)> {
        let header = Kind::TableRow { header: true };
        let is_header = self.text.nodes[at].kind == header;
        let look = Look {
            weight: is_header.then_some(FontWeight::BOLD),
            ..Look::default()
        };
        let cells = self.text.children(at).map(|(cell, node)| {
            let align = match node.kind {
                Kind::TableCell { align } => align,
                _ => Align::default(),
            };
            let align = match align {
                Align::Start if is_header => Align::Center,
                align => align,
            };
            let mut pieces = Vec::new();
            for at in self.inside(cell) {
                self.gather(at, &look, None, &mut pieces);
            }
            let mut line = Line::default();
            for piece in pieces {
                match piece {
                    Piece::Text(text) => line.add(text),
                    // How wide it is isn't known before it is here, so a cell
                    // says what it is of.
                    Piece::Picture(at, link) => {
                        if let Kind::Image { description, .. } = &self.text.nodes[at].kind {
                            line.put(description.clone(), &look, link.as_ref());
                        }
                    }
                }
            }
            (align, line.show())
        });
        cells.collect()
    }
}
