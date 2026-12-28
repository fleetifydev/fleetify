//! Markdown, read for Swift to draw.

use std::collections::HashMap;

use fleetify_content::diagram::{self, Part};
use fleetify_content::links::ImagePolicy;
use fleetify_content::markdown::{Content, Kind};
use fleetify_content::math::{self, ForeignSize, Formula, MathFont};

/// One node of a text. Nodes stand in the order they are read in, each before
/// what it holds.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MarkdownNode {
    pub kind: Kind,
    /// How many of the nodes that follow are inside this one.
    pub inside: usize,
    /// The anchors by which footnotes lead here.
    pub anchors: Vec<String>,
}

/// Reads an agent's text. Its images are loaded only once the user agrees.
#[uniffi::export]
pub fn read_markdown(text: String) -> Vec<MarkdownNode> {
    nodes(&text, ImagePolicy::default())
}

/// Reads what the maker of a plugin wrote. Images of a few well-known hosts are
/// loaded without asking.
#[uniffi::export]
pub fn read_plugin_markdown(text: String) -> Vec<MarkdownNode> {
    nodes(&text, ImagePolicy::KnownHosts)
}

fn nodes(text: &str, images: ImagePolicy) -> Vec<MarkdownNode> {
    let content = Content::parse(text, images);
    let mut anchors = content.notes();
    let nodes = content.nodes.into_iter().enumerate();
    nodes
        .map(|(at, node)| MarkdownNode {
            kind: node.kind,
            inside: node.inside,
            anchors: anchors
                .extract_if(.., |(block, _)| *block == at)
                .map(|(_, name)| name)
                .collect(),
        })
        .collect()
}

/// Sets a formula ([`math::typeset`]).
#[uniffi::export]
pub fn typeset_math(
    tex: &str,
    is_block: bool,
    foreign: HashMap<String, ForeignSize>,
) -> Option<Formula> {
    math::typeset(tex, is_block, &foreign)
}

/// The name of a font of KaTeX's ([`MathFont::name`]).
#[uniffi::export]
pub fn math_font_name(font: MathFont) -> Option<String> {
    font.name().map(str::to_owned)
}

/// What is the same for each formula. See `fleetify_content::math`.
#[derive(Debug, Clone, Copy, PartialEq, uniffi::Record)]
pub struct MathLook {
    pub scale: f32,
    pub line_above: f32,
    pub line_below: f32,
    pub stroke: f32,
    pub unread: u32,
}

#[uniffi::export]
pub fn math_look() -> MathLook {
    MathLook {
        scale: math::SCALE,
        line_above: math::LINE_ABOVE,
        line_below: math::LINE_BELOW,
        stroke: math::STROKE,
        unread: math::UNREAD,
    }
}

/// A part of a diagram's line.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct DiagramPart {
    pub text: String,
    pub kind: DiagramPartKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum DiagramPartKind {
    Text,
    /// An arrow or a box line.
    Connector,
    /// A word in capitals, such as a state's name.
    State,
}

/// The parts of a diagram, its line ends among them.
#[uniffi::export]
pub fn diagram_parts(text: String) -> Vec<DiagramPart> {
    let mut parts = Vec::new();
    for (nth, line) in text.trim_end_matches('\n').split('\n').enumerate() {
        if nth > 0 {
            parts.push(DiagramPart {
                text: "\n".to_owned(),
                kind: DiagramPartKind::Text,
            });
        }
        parts.extend(
            diagram::parts(line)
                .into_iter()
                .map(|(range, part)| DiagramPart {
                    text: line[range].to_owned(),
                    kind: match part {
                        Part::Text => DiagramPartKind::Text,
                        Part::Connector => DiagramPartKind::Connector,
                        Part::State => DiagramPartKind::State,
                    },
                }),
        );
    }
    parts
}
