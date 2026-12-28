//! An element of a web page that the user picked in the browser, to say
//! something about it (`lib/element-ref.ts`).

use std::fmt::Write as _;

use serde::Deserialize;
use serde_json::{Map, Value};

/// How many go with one message.
pub const MOST_ELEMENTS: usize = 8;

const MOST_STYLES: usize = 8;
/// How much of anything is kept, in letters.
const LONGEST: usize = 1000;
const MOST_WITHIN: usize = 6;
const MOST_ATTRIBUTES: usize = 5;
/// The attributes that are told, in this order. Its ID and its classes are in
/// its selector.
const ATTRIBUTES: [&str; 11] = [
    "data-testid",
    "aria-label",
    "role",
    "name",
    "type",
    "placeholder",
    "href",
    "alt",
    "title",
    "for",
    "value",
];

/// Its styles, in the order that they are told in: that of the picker.
const STYLES: [&str; 21] = [
    "display",
    "position",
    "width",
    "height",
    "padding",
    "margin",
    "color",
    "background-color",
    "font-size",
    "font-weight",
    "line-height",
    "text-align",
    "border",
    "border-radius",
    "gap",
    "flex-direction",
    "justify-content",
    "align-items",
    "opacity",
    "overflow",
    "z-index",
];

/// What the page said of it. A page can say anything: what isn't as it should
/// be is left out.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(
    feature = "uniffi",
    derive(uniffi::Record),
    uniffi(name = "PageElement")
)]
pub struct Element {
    pub selector: String,
    pub text: String,
    /// The page that it is on.
    pub address: String,
    pub xpath: Option<String>,
    /// What draws it, where that can be seen, and what draws that.
    pub component: Option<String>,
    pub within: Vec<String>,
    /// Where that is written.
    pub source: Option<String>,
    pub place: Option<ElementPlace>,
    pub attributes: Vec<ElementFact>,
    pub styles: Vec<ElementFact>,
}

/// Where it is on the page, in the page's px.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ElementPlace {
    pub x: i64,
    pub y: i64,
    #[serde(rename = "w")]
    pub width: i64,
    #[serde(rename = "h")]
    pub height: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ElementFact {
    pub name: String,
    pub value: String,
}

/// What the picker in a page says.
#[expect(
    clippy::large_enum_variant,
    reason = "it is handed on once, and never kept"
)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum), uniffi(name = "PagePick"))]
pub enum Pick {
    /// The user picked one, and may have written something about it.
    Element { element: Element, words: String },
    /// This is for the clipboard: the page couldn't put it there itself.
    Copy { text: String },
    /// The user doesn't want to pick any more.
    Dismissed,
}

impl Pick {
    /// Reads what the picker sent. Nothing where that can't be understood.
    pub fn read(said: &str) -> Option<Self> {
        let said: Map<String, Value> = serde_json::from_str(said).ok()?;
        match said.get("action") {
            None => {}
            Some(Value::String(action)) if action == "dismiss" => return Some(Self::Dismissed),
            Some(Value::String(action)) if action == "copy" => {
                let text = text(&said, "value")?;
                return Some(Self::Copy { text });
            }
            Some(_) => return None,
        }
        let within = said.get("componentTree").and_then(Value::as_array);
        let within = within.into_iter().flatten().filter_map(Value::as_str);
        let within = within.filter_map(one_line).take(MOST_WITHIN);
        let place = said.get("rect").cloned();
        let element = Element {
            selector: word(&said, "selector")
                .or_else(|| word(&said, "tag"))
                .unwrap_or_else(|| "element".to_owned()),
            text: text(&said, "text").unwrap_or_default(),
            address: word(&said, "url").unwrap_or_default(),
            xpath: word(&said, "xpath"),
            component: word(&said, "component"),
            // The first is its own.
            within: within.skip(1).collect(),
            source: word(&said, "source"),
            place: place.and_then(|place| serde_json::from_value(place).ok()),
            attributes: facts(&said, "attrs"),
            styles: facts(&said, "styles"),
        };
        let words = text(&said, "prompt").unwrap_or_default().trim().to_owned();
        Some(Self::Element { element, words })
    }
}

fn text(said: &Map<String, Value>, name: &str) -> Option<String> {
    let text = said.get(name)?.as_str()?;
    (!text.is_empty()).then(|| text.to_owned())
}

/// What the page says there, on one line and not too long: it must not read as
/// anything else than a part of the quote.
fn word(said: &Map<String, Value>, name: &str) -> Option<String> {
    one_line(said.get(name)?.as_str()?)
}

fn one_line(text: &str) -> Option<String> {
    let line: String = text
        .chars()
        .take(LONGEST)
        .map(|letter| if breaks(letter) { ' ' } else { letter })
        .collect();
    let line = line.trim();
    (!line.is_empty()).then(|| line.to_owned())
}

/// Whether a line can end there, or be made to look otherwise.
fn breaks(letter: char) -> bool {
    letter.is_control() || matches!(letter, '\u{2028}' | '\u{2029}')
}

fn facts(said: &Map<String, Value>, name: &str) -> Vec<ElementFact> {
    let all = said.get(name).and_then(Value::as_object);
    let all = all.into_iter().flatten().filter_map(|(name, value)| {
        Some(ElementFact {
            name: one_line(name)?,
            value: one_line(value.as_str()?)?,
        })
    });
    all.collect()
}

fn start(text: &str, letters: usize) -> &str {
    let end = text.char_indices().nth(letters);
    end.map_or(text, |(end, _)| &text[..end])
}

impl Element {
    /// What it is called where it goes with a message.
    pub fn name(&self) -> String {
        match &self.component {
            Some(component) => format!("<{component}>"),
            None if self.text.is_empty() => self.selector.clone(),
            None => start(&self.text, 40).replace(breaks, " "),
        }
    }

    /// The same at length.
    pub fn about(&self) -> String {
        let mut about = self.selector.clone();
        if !self.address.is_empty() {
            let _ = write!(about, " · {}", self.address);
        }
        if let Some(source) = &self.source {
            let _ = write!(about, "\n{source}");
        }
        about
    }

    /// What the agent reads of it, in the lines of a quote.
    fn tell(&self, told: &mut String) {
        let _ = write!(told, "> Selected element `{}`", self.selector);
        if !self.address.is_empty() {
            let _ = write!(told, " ({})", self.address);
        }
        if !self.text.is_empty() {
            // Each line of it is in the quote.
            let text = start(&self.text, 500);
            let lines = text.split(breaks).filter(|line| !line.trim().is_empty());
            let text = lines.collect::<Vec<_>>().join("\n> ");
            let _ = write!(told, ": \"{text}\"");
        }
        let mut line = |name: &str, value: &str| {
            let _ = write!(told, "\n> · {name}: {value}");
        };
        if let Some(component) = &self.component {
            let within = self.within.join(" < ");
            if within.is_empty() {
                line("component", component);
            } else {
                line("component", &format!("{component} (in {within})"));
            }
        }
        if let Some(source) = &self.source {
            line("source", source);
        }
        if let Some(xpath) = &self.xpath {
            line("xpath", xpath);
        }
        if let Some(place) = &self.place {
            let ElementPlace {
                x,
                y,
                width,
                height,
            } = place;
            line("size", &format!("{width}×{height} at ({x}, {y})"));
        }
        let styles = STYLES.iter().filter_map(|name| {
            let style = self.styles.iter().find(|style| style.name == *name)?;
            Some(format!("{name}: {}", style.value))
        });
        let styles = styles.take(MOST_STYLES);
        let styles = styles.collect::<Vec<_>>().join("; ");
        if !styles.is_empty() {
            line("styles", &styles);
        }
        let known = |name: &&str| {
            let fact = self.attributes.iter().find(|fact| fact.name == *name)?;
            Some(format!("{name}=\"{}\"", start(&fact.value, 80)))
        };
        let attributes = ATTRIBUTES.iter().filter_map(known).take(MOST_ATTRIBUTES);
        let attributes = attributes.collect::<Vec<_>>().join(" ");
        if !attributes.is_empty() {
            line("attrs", &attributes);
        }
    }
}

/// A message about these elements, which are told of before what the user wrote.
pub fn about<'a>(elements: impl Iterator<Item = &'a Element>, words: &str) -> String {
    let mut told = String::new();
    for element in elements {
        if !told.is_empty() {
            told.push('\n');
        }
        element.tell(&mut told);
    }
    match (told.is_empty(), words.is_empty()) {
        (true, _) => words.to_owned(),
        (false, true) => told,
        (false, false) => format!("{told}\n\n{words}"),
    }
}
