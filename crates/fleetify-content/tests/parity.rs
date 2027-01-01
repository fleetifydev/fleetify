//! Holds the port to what the web UI of Fleetify 0.4.0 and earlier showed for the
//! same text, which is recorded in `tests/fixtures/` (docs/TESTING.md).

use fleetify_content::diagram::{self, Part};
use fleetify_content::directives;
use fleetify_content::links::{image_source, ImagePolicy, ImageSource, LinkTarget};
use fleetify_content::markdown::{Children, Content, ContentNode, Kind};
use serde_json::{json, Value};

fn fixture(name: &str) -> Vec<Value> {
    let file = format!("{}/tests/fixtures/{name}.json", env!("CARGO_MANIFEST_DIR"));
    let text = std::fs::read_to_string(&file).unwrap_or_else(|e| panic!("{file}: {e}"));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{file}: {e}"))
}

/// The nodes as the fixture writes them: each a list of its name, what is
/// known of it, and the nodes in it.
fn tree(content: &Content, nodes: Children<'_>) -> Vec<Value> {
    let node = |(at, node): (usize, &ContentNode)| {
        let mut written = head(&node.kind);
        written.extend(tree(content, content.children(at)));
        Value::Array(written)
    };
    nodes.map(node).collect()
}

fn head(kind: &Kind) -> Vec<Value> {
    let head = match kind {
        Kind::Paragraph => json!(["p"]),
        Kind::Heading { level } => json!([format!("h{level}")]),
        Kind::Quote => json!(["blockquote"]),
        Kind::List { start: None } => json!(["ul"]),
        // The chat numbers every list from 1, whatever it starts from.
        Kind::List { .. } => json!(["ol"]),
        Kind::ListItem { checked } => json!(["li", checked]),
        Kind::CodeBlock {
            text,
            diagram: true,
            ..
        } => json!(["diagram", lines(text)]),
        Kind::CodeBlock { language, text, .. } => json!(["code-block", language, text, false]),
        Kind::Table => json!(["table"]),
        Kind::TableRow { header } => json!(["row", header]),
        // The chat aligns every cell alike.
        Kind::TableCell { .. } => json!(["cell"]),
        Kind::Rule => json!(["hr"]),
        Kind::Math { tex, block } => json!(["math", block, tex]),
        Kind::Text(text) => json!(["text", text]),
        Kind::Emphasis => json!(["em"]),
        Kind::Strong => json!(["strong"]),
        Kind::Strikethrough => json!(["del"]),
        Kind::Superscript => json!(["sup"]),
        Kind::Code(code) => json!(["code", code]),
        Kind::Break => json!(["br"]),
        Kind::Link { target, .. } => json!(["a", link(target)]),
        Kind::Image {
            source,
            description,
            ..
        } => match source {
            ImageSource::Load(url) => json!(["img", "load", url, description]),
            ImageSource::Ask { host, .. } => json!(["img", "ask", host, description]),
            ImageSource::Description => json!(["img", "alt", description]),
        },
    };
    match head {
        Value::Array(head) => head,
        other => vec![other],
    }
}

fn link(target: &LinkTarget) -> Value {
    match target {
        LinkTarget::External(url) => json!(["external", url]),
        LinkTarget::Anchor(id) => json!(["anchor", id]),
        LinkTarget::File(file) => json!(["file", file.path, file.line, file.column]),
        LinkTarget::Blocked => json!(["blocked"]),
    }
}

fn lines(text: &str) -> Value {
    let part = |line: &str, (range, part): (std::ops::Range<usize>, Part)| {
        let name = match part {
            Part::Text => "text",
            Part::Connector => "connector",
            Part::State => "state",
        };
        json!([line[range], name])
    };
    // The renderer keeps an empty line's height with a space.
    let line = |line: &str| match line {
        "" => json!([["\u{a0}", "text"]]),
        line => diagram::parts(line)
            .into_iter()
            .map(|p| part(line, p))
            .collect(),
    };
    text.trim_end_matches('\n').split('\n').map(line).collect()
}

#[test]
fn markdown_shows_as_in_the_ui() {
    let mut wrong = Vec::new();
    let cases = fixture("markdown");
    for case in &cases {
        let text = case["text"].as_str().expect("a text");
        let text = directives::strip_directives(text);
        let content = Content::parse(&text, ImagePolicy::Ask);
        let got = Value::Array(tree(&content, content.blocks()));
        if got != case["is"] {
            wrong.push(format!("{text:?}\n  here: {got}\n  UI:   {}", case["is"]));
        }
    }
    let (count, all) = (wrong.len(), cases.len());
    assert!(wrong.is_empty(), "{count} of {all}:\n{}", wrong.join("\n"));
}

#[test]
fn directives_are_hidden_as_in_the_ui() {
    for case in fixture("directives") {
        let text = case["text"].as_str().expect("a text");
        let got = json!({
            "user": directives::clean_user_text(text),
            "reply": directives::strip_directives(text),
            "streaming": directives::strip_streaming(text),
            "spawns": directives::count_spawns(text),
            "neutral": directives::neutralize(text),
        });
        assert_eq!(got, case["is"], "{text:?}");
    }
}

#[test]
fn images_load_or_ask_as_in_the_ui() {
    for case in fixture("images") {
        let url = case["url"].as_str().expect("a URL");
        let policy = match case["policy"].as_str() {
            Some("ask") => ImagePolicy::Ask,
            _ => ImagePolicy::KnownHosts,
        };
        let got = match image_source(url, policy) {
            ImageSource::Load(src) => json!({ "kind": "load", "src": src }),
            ImageSource::Ask { url, host } => json!({ "kind": "ask", "src": url, "host": host }),
            ImageSource::Description => json!({ "kind": "alt" }),
        };
        assert_eq!(got, case["is"], "{url} {policy:?}");
    }
}
