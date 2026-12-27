//! The tokens as a Swift file for the macOS app, in SwiftUI's types.

use std::fmt::Write as _;

use anyhow::{bail, Result};

use super::source::{Color, Group, Node, Token, Tokens, Value};
use super::{doc, upper_camel, HEADER};

/// The types the values below are made of.
const TYPES: &str = "
import SwiftUI

/// A shadow, measured as CSS measures it: SwiftUI's `radius` is half of `blur`.
struct TokenShadow: Equatable {
    let color: Color
    let x: CGFloat
    let y: CGFloat
    let blur: CGFloat
    let spread: CGFloat
    /// Drawn inside the box instead of around it.
    let inset: Bool
}

/// A timing curve: CSS `cubic-bezier(x1, y1, x2, y2)`.
struct TokenCurve: Equatable {
    let x1: Double
    let y1: Double
    let x2: Double
    let y2: Double

    /// The curve over `duration`, in seconds.
    func animation(_ duration: TimeInterval) -> Animation {
        .timingCurve(x1, y1, x2, y2, duration: duration)
    }
}

extension Color {
    /// A colour from `0xRRGGBB` in sRGB.
    fileprivate init(hex: UInt32, opacity: Double = 1) {
        self.init(
            .sRGB,
            red: Double((hex >> 16) & 0xff) / 255,
            green: Double((hex >> 8) & 0xff) / 255,
            blue: Double(hex & 0xff) / 255,
            opacity: opacity
        )
    }
}
";

pub fn swift(tokens: &Tokens) -> Result<String> {
    let mut out = format!("{HEADER}\n{TYPES}");
    structs(
        &mut out,
        "Theme",
        "A theme's colours and shadows.",
        &tokens.light,
    );
    out += "\nextension Theme {\n";
    for (name, theme) in [("light", &tokens.light), ("dark", &tokens.dark)] {
        let _ = write!(out, "    static let {name} = ");
        literal(&mut out, "Theme", theme, 1)?;
        out.push('\n');
    }
    out += "}\n";
    for (name, node) in &tokens.shared.children {
        if let Node::Group(group) = node {
            out.push('\n');
            namespace(&mut out, name, group, 0)?;
        }
    }
    Ok(out)
}

fn lower_camel(name: &str) -> String {
    let name = upper_camel(name);
    let mut chars = name.chars();
    let first = chars.next().map(|c| c.to_ascii_lowercase());
    first.into_iter().chain(chars).collect()
}

/// `group` as a struct called `name`, then the structs of the groups in it.
fn structs(out: &mut String, name: &str, note: &str, group: &Group) {
    out.push('\n');
    if !note.is_empty() {
        let _ = writeln!(out, "/// {note}");
    }
    let _ = writeln!(out, "struct {name}: Equatable {{");
    for (field, node) in &group.children {
        let kind = match node {
            Node::Group(_) => format!("{name}{}", upper_camel(field)),
            Node::Token(token) => {
                if let Some(doc) = doc(token.note.as_deref(), &token.css) {
                    let _ = writeln!(out, "    /// {doc}");
                }
                kind(&token.value).to_owned()
            }
        };
        let _ = writeln!(out, "    let {}: {kind}", lower_camel(field));
    }
    out.push_str("}\n");
    for (field, node) in &group.children {
        if let Node::Group(group) = node {
            let note = group.note.as_deref().unwrap_or_default();
            structs(out, &format!("{name}{}", upper_camel(field)), note, group);
        }
    }
}

/// The value of the struct `name` that `group` describes.
fn literal(out: &mut String, name: &str, group: &Group, depth: usize) -> Result<()> {
    let indent = "    ".repeat(depth);
    let _ = writeln!(out, "{name}(");
    for (i, (field, node)) in group.children.iter().enumerate() {
        let _ = write!(out, "{indent}    {}: ", lower_camel(field));
        match node {
            Node::Group(group) => {
                literal(
                    out,
                    &format!("{name}{}", upper_camel(field)),
                    group,
                    depth + 1,
                )?;
            }
            Node::Token(token) => out.push_str(&value(&token.value)?),
        }
        out.push_str(if i + 1 < group.children.len() {
            ",\n"
        } else {
            "\n"
        });
    }
    let _ = write!(out, "{indent})");
    Ok(())
}

/// `group` as an enum without cases, which is how Swift names a set of
/// constants.
fn namespace(out: &mut String, name: &str, group: &Group, depth: usize) -> Result<()> {
    let indent = "    ".repeat(depth);
    if let Some(note) = &group.note {
        let _ = writeln!(out, "{indent}/// {note}");
    }
    let _ = writeln!(out, "{indent}enum {} {{", upper_camel(name));
    for (i, (name, node)) in group.children.iter().enumerate() {
        match node {
            Node::Group(group) => {
                if i > 0 {
                    out.push('\n');
                }
                namespace(out, name, group, depth + 1)?;
            }
            Node::Token(token) => constant(out, name, token, &indent)?,
        }
    }
    let _ = writeln!(out, "{indent}}}");
    Ok(())
}

fn constant(out: &mut String, name: &str, token: &Token, indent: &str) -> Result<()> {
    if let Some(doc) = doc(token.note.as_deref(), &token.css) {
        let _ = writeln!(out, "{indent}    /// {doc}");
    }
    let _ = writeln!(
        out,
        "{indent}    static let {}: {} = {}",
        lower_camel(name),
        kind(&token.value),
        value(&token.value)?
    );
    Ok(())
}

fn kind(value: &Value) -> &'static str {
    match value {
        Value::Color(_) => "Color",
        Value::Length(_) | Value::Number(_) => "CGFloat",
        Value::Millis(_) => "TimeInterval",
        Value::Curve(_) => "TokenCurve",
        Value::Shadows(_) => "[TokenShadow]",
        Value::Families(_) => "[String]",
        Value::Weight(_) => "Font.Weight",
    }
}

fn value(value: &Value) -> Result<String> {
    Ok(match value {
        Value::Color(c) => color(*c),
        Value::Length(n) | Value::Number(n) => n.to_string(),
        Value::Millis(ms) => (f64::from(*ms) / 1000.0).to_string(),
        Value::Curve([x1, y1, x2, y2]) => {
            format!("TokenCurve(x1: {x1}, y1: {y1}, x2: {x2}, y2: {y2})")
        }
        Value::Shadows(shadows) => {
            let shadows: Vec<_> = shadows
                .iter()
                .map(|s| {
                    format!(
                        "TokenShadow(color: {}, x: {}, y: {}, blur: {}, spread: {}, inset: {})",
                        color(s.color),
                        s.x,
                        s.y,
                        s.blur,
                        s.spread,
                        s.inset
                    )
                })
                .collect();
            format!("[{}]", shadows.join(", "))
        }
        // A family's name has no character that Rust and Swift escape differently.
        Value::Families(names) => format!("{names:?}"),
        Value::Weight(weight) => match weight {
            100 => ".ultraLight",
            200 => ".thin",
            300 => ".light",
            400 => ".regular",
            500 => ".medium",
            600 => ".semibold",
            700 => ".bold",
            800 => ".heavy",
            900 => ".black",
            _ => bail!("SwiftUI has no name for the weight {weight}"),
        }
        .to_owned(),
    })
}

fn color(Color { hex, alpha }: Color) -> String {
    if alpha == 1.0 {
        format!("Color(hex: 0x{hex:06x})")
    } else {
        format!("Color(hex: 0x{hex:06x}, opacity: {alpha})")
    }
}
