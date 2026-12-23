//! The tokens as a Rust module. rustfmt leaves it alone (lib.rs), so a token
//! is a line, and a change to it is one line of a diff.

use std::fmt::Write as _;

use super::source::{Color, Group, Node, Token, Tokens, Value};
use super::{doc, upper_camel, HEADER};

pub fn rust(tokens: &Tokens) -> String {
    let mut out = format!("{HEADER}\n\nuse crate::Color;\n");
    structs(
        &mut out,
        "Theme",
        "A theme's colours and shadows.",
        &tokens.light,
    );
    for (name, note, theme) in [
        ("LIGHT", "The light theme.", &tokens.light),
        ("DARK", "The dark theme.", &tokens.dark),
    ] {
        out += &format!("\n/// {note}\npub static {name}: Theme = ");
        literal(&mut out, "Theme", theme, 0);
        out += ";\n";
    }
    modules(&mut out, &tokens.shared, 0);
    out
}

fn snake(name: &str) -> String {
    name.replace('-', "_")
}

/// `group` as a struct called `name`, then the structs of the groups in it.
fn structs(out: &mut String, name: &str, note: &str, group: &Group) {
    out.push('\n');
    if !note.is_empty() {
        out.push_str(&format!("/// {note}\n"));
    }
    out.push_str(&format!(
        "#[derive(Debug, Clone, Copy, PartialEq)]\npub struct {name} {{\n"
    ));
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
        let _ = writeln!(out, "    pub {}: {kind},", snake(field));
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
fn literal(out: &mut String, name: &str, group: &Group, depth: usize) {
    let indent = "    ".repeat(depth);
    let _ = writeln!(out, "{name} {{");
    for (field, node) in &group.children {
        let _ = write!(out, "{indent}    {}: ", snake(field));
        match node {
            Node::Group(group) => {
                literal(
                    out,
                    &format!("{name}{}", upper_camel(field)),
                    group,
                    depth + 1,
                );
            }
            Node::Token(token) => out.push_str(&value(&token.value)),
        }
        out.push_str(",\n");
    }
    let _ = write!(out, "{indent}}}");
}

/// The groups in `group` as modules, its tokens as constants.
fn modules(out: &mut String, group: &Group, depth: usize) {
    let indent = "    ".repeat(depth);
    for (i, (name, node)) in group.children.iter().enumerate() {
        match node {
            Node::Group(group) => {
                if depth == 0 || i > 0 {
                    out.push('\n');
                }
                if let Some(note) = &group.note {
                    let _ = writeln!(out, "{indent}/// {note}");
                }
                let _ = writeln!(out, "{indent}pub mod {} {{", snake(name));
                modules(out, group, depth + 1);
                let _ = writeln!(out, "{indent}}}");
            }
            Node::Token(token) => constant(out, name, token, &indent),
        }
    }
}

fn constant(out: &mut String, name: &str, token: &Token, indent: &str) {
    if let Some(doc) = doc(token.note.as_deref(), &token.css) {
        let _ = writeln!(out, "{indent}/// {doc}");
    }
    let name = snake(name).to_uppercase();
    let _ = writeln!(
        out,
        "{indent}pub const {name}: {} = {};",
        kind(&token.value),
        value(&token.value)
    );
}

fn kind(value: &Value) -> &'static str {
    match value {
        Value::Color(_) => "Color",
        Value::Length(_) | Value::Number(_) => "f32",
        Value::Millis(_) => "std::time::Duration",
        Value::Curve(_) => "crate::CubicBezier",
        Value::Shadows(_) => "&'static [crate::Shadow]",
        Value::Families(_) => "&[&str]",
        Value::Weight(_) => "u16",
    }
}

fn value(value: &Value) -> String {
    match value {
        Value::Color(c) => color(*c),
        Value::Length(n) | Value::Number(n) => format!("{n:?}"),
        Value::Millis(ms) => format!("std::time::Duration::from_millis({ms})"),
        Value::Curve([x1, y1, x2, y2]) => {
            format!("crate::CubicBezier {{ x1: {x1:?}, y1: {y1:?}, x2: {x2:?}, y2: {y2:?} }}")
        }
        Value::Shadows(shadows) => {
            let shadows: Vec<_> = shadows
                .iter()
                .map(|s| {
                    format!(
                        "crate::Shadow {{ color: {}, x: {:?}, y: {:?}, blur: {:?}, spread: {:?}, inset: {} }}",
                        color(s.color), s.x, s.y, s.blur, s.spread, s.inset
                    )
                })
                .collect();
            format!("&[{}]", shadows.join(", "))
        }
        Value::Families(names) => format!("&{names:?}"),
        Value::Weight(weight) => weight.to_string(),
    }
}

fn color(Color { hex, alpha }: Color) -> String {
    if alpha == 1.0 {
        format!("Color::rgb(0x{hex:06x})")
    } else {
        format!("Color::rgba(0x{hex:06x}, {alpha:?})")
    }
}
