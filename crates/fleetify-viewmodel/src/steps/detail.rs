//! What a tool was given and what it answered, made ready for the card of its
//! call (`message/tool-detail.tsx`, `tool-views.tsx`).

use serde_json::{Map, Value};

/// The input without what says nothing.
pub fn worth_showing(input: &Value) -> Map<String, Value> {
    let says_something = |value: &Value| match value {
        Value::Null => false,
        Value::String(text) => !text.trim().is_empty(),
        Value::Object(fields) => !(fields.len() == 1 && fields.contains_key("type")),
        _ => true,
    };
    let fields = input.as_object().into_iter().flatten();
    fields
        .filter(|(key, value)| !matches!(key.as_str(), "_kind" | "_title") && says_something(value))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect()
}

/// The image that a tool answered with, as a `data:` URL.
pub fn picture_of(output: &str) -> Option<String> {
    if !output.starts_with('{') || output.len() < 64 {
        return None;
    }
    let answer: Value = serde_json::from_str(output).ok()?;
    let source = &answer["source"];
    if answer["type"] != "image" || source["type"] != "base64" {
        return None;
    }
    let (kind, data) = (source["media_type"].as_str()?, source["data"].as_str()?);
    Some(format!("data:{kind};base64,{data}"))
}

/// What an agent read of a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileLines<'a> {
    /// The number that the tool put before each line, empty where it put none.
    /// `None` when they aren't numbered.
    pub numbers: Option<Vec<&'a str>>,
    pub lines: Vec<&'a str>,
}

impl<'a> FileLines<'a> {
    pub fn read(output: &'a str) -> Self {
        let lines: Vec<_> = output.trim_end_matches('\n').split('\n').collect();
        let numbered: Vec<_> = lines.iter().map(|line| numbered(line)).collect();
        let count = numbered.iter().flatten().count();
        // More than one, and more than half of them.
        if count < 2 || count * 2 <= lines.len() {
            return Self {
                numbers: None,
                lines,
            };
        }
        let apart = numbered.into_iter().zip(lines);
        let (numbers, lines) = apart
            .map(|(numbered, line)| numbered.unwrap_or(("", line)))
            .unzip();
        Self {
            numbers: Some(numbers),
            lines,
        }
    }
}

/// The number that a tool put before a line, and the line.
fn numbered(line: &str) -> Option<(&str, &str)> {
    let line = line.trim_start();
    let digits = line.bytes().take_while(u8::is_ascii_digit).count();
    let (number, rest) = line.split_at(digits);
    let line = rest.strip_prefix(['→', '\t'])?;
    (digits > 0).then_some((number, line))
}
