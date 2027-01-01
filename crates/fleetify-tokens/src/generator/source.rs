//! Reads `tokens/*.json`: the Design Tokens Community Group's format, 2025.10
//! (https://www.designtokens.org/tr/2025.10/format/), as far as these files use
//! it. Whatever else the format allows is an error here rather than ignored.

use std::path::Path;

use anyhow::{bail, ensure, Context, Result};

use super::json::Json;

/// The files with a `light` and a `dark` group of the same names.
const THEMED: [&str; 2] = ["color", "shadow"];
/// The files whose values are the same in both themes.
const SHARED: [&str; 4] = ["typography", "space", "radius", "motion"];

/// Our key in a token's `$extensions`: `css`, the variables that the web UI of
/// 0.4.0 had for the same value, and `in`, the selector that set them if it
/// wasn't the root.
const EXTENSION: &str = "dev.fleetify";

/// Swift's keywords a token could be called. Rust's own build says when a name
/// is one of its keywords; Swift's only on a Mac.
const SWIFT_KEYWORDS: [&str; 24] = [
    "as",
    "break",
    "case",
    "class",
    "continue",
    "default",
    "do",
    "else",
    "enum",
    "extension",
    "false",
    "for",
    "func",
    "if",
    "import",
    "in",
    "is",
    "let",
    "return",
    "static",
    "switch",
    "true",
    "var",
    "while",
];

pub struct Tokens {
    /// The light theme: a group for each themed file.
    pub light: Group,
    /// The dark theme, with the names of `light` in the same order.
    pub dark: Group,
    /// A group for each file without themes.
    pub shared: Group,
}

#[derive(Default)]
pub struct Group {
    pub note: Option<String>,
    pub children: Vec<(String, Node)>,
}

pub enum Node {
    Group(Group),
    Token(Token),
}

pub struct Token {
    pub note: Option<String>,
    pub css: Vec<String>,
    pub value: Value,
}

pub enum Value {
    Color(Color),
    /// In CSS pixels.
    Length(f64),
    Millis(u32),
    Curve([f64; 4]),
    Shadows(Vec<Shadow>),
    Families(Vec<String>),
    Weight(u16),
    Number(f64),
}

#[derive(Clone, Copy)]
pub struct Color {
    /// `0xRRGGBB`.
    pub hex: u32,
    pub alpha: f64,
}

pub struct Shadow {
    pub color: Color,
    pub x: f64,
    pub y: f64,
    pub blur: f64,
    pub spread: f64,
    pub inset: bool,
}

/// The tokens in `dir`.
pub fn read(dir: &Path) -> Result<Tokens> {
    let mut tokens = Tokens {
        light: Group::default(),
        dark: Group::default(),
        shared: Group::default(),
    };
    for name in THEMED {
        let file = read_file(dir, name)?;
        let Ok([light, dark]) = <[_; 2]>::try_from(file.children) else {
            bail!("{name}.json: has to hold `light` and `dark`, and nothing else");
        };
        match (light, dark) {
            ((l, Node::Group(light)), (d, Node::Group(dark))) if l == "light" && d == "dark" => {
                same_names(&light, &dark).with_context(|| format!("{name}.json"))?;
                tokens
                    .light
                    .children
                    .push((name.to_owned(), Node::Group(light)));
                tokens
                    .dark
                    .children
                    .push((name.to_owned(), Node::Group(dark)));
            }
            _ => bail!("{name}.json: has to hold `light` and then `dark`"),
        }
    }
    for name in SHARED {
        let file = read_file(dir, name)?;
        tokens
            .shared
            .children
            .push((name.to_owned(), Node::Group(file)));
    }
    Ok(tokens)
}

fn read_file(dir: &Path, name: &str) -> Result<Group> {
    let path = dir.join(format!("{name}.json"));
    let text =
        std::fs::read_to_string(&path).with_context(|| format!("can't read {}", path.display()))?;
    let json: Json = serde_json::from_str(&text).with_context(|| format!("{name}.json"))?;
    match node(&json, None).with_context(|| format!("{name}.json"))? {
        Node::Group(group) => Ok(group),
        Node::Token(_) => bail!("{name}.json: is a token, not a group"),
    }
}

/// Both themes have the same tokens, of the same types, in the same order.
fn same_names(light: &Group, dark: &Group) -> Result<()> {
    let mut rest = dark.children.iter();
    for (name, light) in &light.children {
        let Some((dark_name, dark)) = rest.next() else {
            bail!("`dark` has no `{name}`");
        };
        ensure!(
            name == dark_name,
            "`light` has `{name}` where `dark` has `{dark_name}`"
        );
        match (light, dark) {
            (Node::Group(light), Node::Group(dark)) => {
                same_names(light, dark).with_context(|| name.clone())?;
            }
            (Node::Token(light), Node::Token(dark)) => ensure!(
                std::mem::discriminant(&light.value) == std::mem::discriminant(&dark.value),
                "`{name}` has another type in `dark`"
            ),
            _ => bail!("`{name}` is a group in one theme and a token in the other"),
        }
    }
    if let Some((name, _)) = rest.next() {
        bail!("`light` has no `{name}`");
    }
    Ok(())
}

/// A group or a token. `kind` is the `$type` the groups around it give it.
fn node(json: &Json, kind: Option<&str>) -> Result<Node> {
    let entries = json.as_object().context("not an object")?;
    let kind = match json.get("$type") {
        Some(own) => Some(own.as_str().context("`$type` isn't text")?),
        None => kind,
    };
    let note = match json.get("$description") {
        Some(note) => Some(
            note.as_str()
                .context("`$description` isn't text")?
                .to_owned(),
        ),
        None => None,
    };
    let mut children = Vec::new();
    for (name, child) in entries {
        match name.as_str() {
            "$type" | "$description" | "$value" | "$extensions" => continue,
            _ if name.starts_with('$') => bail!("`{name}` isn't supported"),
            _ => {}
        }
        check_name(name)?;
        let child = node(child, kind).with_context(|| name.clone())?;
        children.push((name.clone(), child));
    }
    let Some(value) = json.get("$value") else {
        ensure!(
            json.get("$extensions").is_none(),
            "`$extensions` on a group"
        );
        return Ok(Node::Group(Group { note, children }));
    };
    ensure!(children.is_empty(), "a token can't hold other tokens");
    let kind = kind.context("has no `$type`")?;
    Ok(Node::Token(Token {
        note,
        css: css(json)?,
        value: self::value(kind, value)?,
    }))
}

fn check_name(name: &str) -> Result<()> {
    ensure!(
        name.starts_with(|c: char| c.is_ascii_lowercase())
            && !name.ends_with('-')
            && !name.contains("--")
            && name
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'),
        "`{name}`: a name is lower-case words joined by `-`"
    );
    ensure!(
        !SWIFT_KEYWORDS.contains(&name),
        "`{name}` is a keyword in Swift"
    );
    Ok(())
}

/// The CSS variables a token's extension names.
fn css(token: &Json) -> Result<Vec<String>> {
    let Some(ours) = token.get("$extensions").and_then(|e| e.get(EXTENSION)) else {
        return Ok(Vec::new());
    };
    for (key, _) in ours.as_object().context("our extension isn't an object")? {
        ensure!(
            key == "css" || key == "in",
            "`{key}` isn't part of our extension"
        );
    }
    let names = ours.get("css").and_then(Json::as_list);
    names
        .context("our extension has no `css` list")?
        .iter()
        .map(|name| {
            Ok(name
                .as_str()
                .context("`css` holds something other than text")?
                .to_owned())
        })
        .collect()
}

fn value(kind: &str, json: &Json) -> Result<Value> {
    if json.as_str().is_some_and(|text| text.starts_with('{')) {
        bail!("a reference to another token isn't supported");
    }
    Ok(match kind {
        "color" => Value::Color(color(json)?),
        "dimension" => Value::Length(measure(json, "px")?),
        "duration" => {
            let millis = measure(json, "ms")?;
            ensure!(
                (0.0..=60_000.0).contains(&millis) && millis.fract() == 0.0,
                "not whole milliseconds up to a minute"
            );
            // Lossless: just checked.
            Value::Millis(millis as u32)
        }
        "cubicBezier" => {
            let points = numbers(json)?;
            let curve = <[f64; 4]>::try_from(points)
                .ok()
                .context("a curve has four numbers")?;
            ensure!(
                [curve[0], curve[2]].iter().all(|x| (0.0..=1.0).contains(x)),
                "a curve's x can't leave 0 to 1"
            );
            Value::Curve(curve)
        }
        "shadow" => {
            let shadows = json.as_list().context("not a list of shadows")?;
            Value::Shadows(shadows.iter().map(shadow).collect::<Result<_>>()?)
        }
        "fontFamily" => {
            let names = json.as_list().context("not a list of families")?;
            let names = names.iter().map(|n| n.as_str().map(str::to_owned));
            Value::Families(
                names
                    .collect::<Option<_>>()
                    .context("a family isn't text")?,
            )
        }
        "fontWeight" => {
            let weight = json.as_number().context("not a number")?;
            ensure!(
                (1.0..=1000.0).contains(&weight) && weight.fract() == 0.0,
                "a weight is a whole number from 1 to 1000"
            );
            // Lossless: just checked.
            Value::Weight(weight as u16)
        }
        "number" => Value::Number(json.as_number().context("not a number")?),
        other => bail!("the type `{other}` isn't supported"),
    })
}

/// The number of `{ "value": …, "unit": … }`, which has to be in `unit`.
fn measure(json: &Json, unit: &str) -> Result<f64> {
    let own = json.get("unit").and_then(Json::as_str);
    ensure!(own == Some(unit), "the unit has to be `{unit}`");
    json.get("value")
        .and_then(Json::as_number)
        .context("has no number")
}

fn numbers(json: &Json) -> Result<Vec<f64>> {
    let items = json.as_list().context("not a list")?;
    items
        .iter()
        .map(|n| n.as_number().context("not a number"))
        .collect()
}

/// An sRGB colour. `hex`, which the format leaves optional, is required: it is
/// what people read, and it has to agree with `components`.
fn color(json: &Json) -> Result<Color> {
    let space = json.get("colorSpace").and_then(Json::as_str);
    ensure!(space == Some("srgb"), "the colour space has to be `srgb`");
    let text = json
        .get("hex")
        .and_then(Json::as_str)
        .context("the colour has no `hex`")?;
    let digits = text.strip_prefix('#').filter(|d| d.len() == 6);
    let hex = digits
        .and_then(|digits| u32::from_str_radix(digits, 16).ok())
        .with_context(|| format!("`{text}` isn't #rrggbb"))?;

    let components = numbers(
        json.get("components")
            .context("the colour has no `components`")?,
    )?;
    let [_, bytes @ ..] = hex.to_be_bytes();
    let agree = components.len() == bytes.len()
        && components
            .iter()
            .zip(bytes)
            .all(|(part, byte)| (part * 255.0).round() == f64::from(byte));
    if !agree {
        let parts = bytes.map(|byte| (f64::from(byte) / 255.0 * 10_000.0).round() / 10_000.0);
        bail!("`components` and `hex` are two colours; {text} is {parts:?}");
    }

    let alpha = match json.get("alpha") {
        Some(alpha) => alpha.as_number().context("`alpha` isn't a number")?,
        None => 1.0,
    };
    ensure!((0.0..=1.0).contains(&alpha), "`alpha` can't leave 0 to 1");
    Ok(Color { hex, alpha })
}

fn shadow(json: &Json) -> Result<Shadow> {
    let part = |name: &str| -> Result<f64> {
        let value = json
            .get(name)
            .with_context(|| format!("the shadow has no `{name}`"))?;
        measure(value, "px").with_context(|| name.to_owned())
    };
    Ok(Shadow {
        color: color(json.get("color").context("the shadow has no `color`")?)?,
        x: part("offsetX")?,
        y: part("offsetY")?,
        blur: part("blur")?,
        spread: part("spread")?,
        inset: match json.get("inset") {
            None => false,
            Some(Json::Bool(inset)) => *inset,
            Some(_) => bail!("`inset` isn't true or false"),
        },
    })
}
