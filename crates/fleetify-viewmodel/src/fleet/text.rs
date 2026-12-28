//! The words of the map's quiet lines.

use std::sync::LazyLock;

use regex::Regex;
use serde_json::Value;

use crate::js;

/// `$pattern`, compiled once.
macro_rules! regex {
    ($pattern:expr) => {{
        static RE: LazyLock<Regex> =
            LazyLock::new(|| Regex::new($pattern).expect("the pattern is well formed"));
        &*RE
    }};
}

/// The models the agents offer, by ID, as the model picker names them.
/// Mirrors `CLI_MODELS` in `ui/src/lib/picker-groups.ts`.
#[rustfmt::skip]
pub const MODEL_LABELS: &[(&str, &str)] = &[
    ("claude-fable-5-2", "Fable 5.2"),
    ("claude-fable-5-1", "Fable 5.1"),
    ("claude-fable-5", "Fable 5"),
    ("claude-opus-5-5", "Opus 5.5"),
    ("claude-opus-5", "Opus 5"),
    ("claude-opus-5[1m]", "Opus 5 (1M context)"),
    ("claude-sonnet-5-5", "Sonnet 5.5"),
    ("claude-sonnet-5", "Sonnet 5"),
    ("claude-haiku-5-5", "Haiku 5.5"),
    ("claude-haiku-4-5-20251001", "Haiku 4.5"),
    ("claude-opus-4-8", "Opus 4.8"),
    ("claude-sonnet-4-6", "Sonnet 4.6"),
    ("gpt-5.2", "GPT-5.2"),
    ("gpt-5.4", "GPT-5.4"),
    ("gpt-5.5", "GPT-5.5"),
    ("kimi-k2.6", "Kimi K2.6"),
    ("kimi-k2.6-thinking", "Kimi K2.6 Thinking"),
    ("kimi-k2.6-agent", "Kimi K2.6 Agent"),
    ("default", "OpenClaw (configured model)"),
    ("gemini-3.5-flash-medium", "Gemini 3.5 Flash (Medium)"),
    ("gemini-3.5-flash-high", "Gemini 3.5 Flash (High)"),
    ("gemini-3.1-pro-low", "Gemini 3.1 Pro (Low)"),
    ("gemini-3.1-pro-high", "Gemini 3.1 Pro (High)"),
    ("claude-sonnet-4-6-thinking", "Claude Sonnet 4.6 (Thinking)"),
    ("claude-opus-4-6-thinking", "Claude Opus 4.6 (Thinking)"),
    ("gpt-oss-120b-medium", "GPT-OSS 120B (Medium)"),
    ("opencode/big-pickle", "Big Pickle"),
    ("opencode/deepseek-v4.1-flash-free", "DeepSeek V4.1 Flash"),
    ("opencode/mimo-v2.6-flash-free", "MiMo V2.6 Flash"),
    ("opencode/nemotron-3.5-super-vl-free", "Nemotron 3.5 Super VL"),
    ("grok-build-0.1", "Grok Build 0.1"),
    ("grok-4.3", "Grok 4.3"),
];

/// `text` without markdown's marks, for one quiet line.
pub fn plain(text: &str) -> String {
    let text = regex!(r"\[([^\]]+)\]\([^)]*\)").replace_all(text, "$1");
    let text = regex!(r"\*\*|__|`").replace_all(&text, "");
    let text = regex!(r"(?m)^#+[\s\u{feff}]*").replace_all(&text, "");
    let text = regex!(r"(?m)^[\s\u{feff}]*[-*][\s\u{feff}]+").replace_all(&text, "");
    js::trim(&text).to_owned()
}

/// The one line a reply is shown by.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gist {
    /// Its last paragraph of prose, where it says what it did, or asks.
    pub text: String,
    /// Whether there is more to read than the line.
    pub more: bool,
}

/// The gist of a reply written in markdown. Tables and code are left out.
pub fn gist(markdown: &str) -> Gist {
    let mut paragraphs: Vec<Vec<&str>> = vec![vec![]];
    let (mut fenced, mut more) = (false, false);
    for line in markdown.split('\n').map(js::trim) {
        if line.starts_with("```") {
            fenced = !fenced;
            more = true;
        } else if fenced || line.starts_with('|') {
            more = true;
        } else if line.is_empty() {
            paragraphs.push(vec![]);
        } else if let Some(paragraph) = paragraphs.last_mut() {
            paragraph.push(line);
        }
    }
    paragraphs.retain(|paragraph| !paragraph.is_empty());
    let last = paragraphs.last().map(|lines| lines.join(" "));
    Gist {
        text: plain(&last.unwrap_or_default()),
        more: more || paragraphs.len() > 1,
    }
}

/// A model's name where the picker offers it, else its ID.
pub fn offered_name(id: &str) -> String {
    let known = MODEL_LABELS.iter().find(|(known, _)| *known == id);
    known.map_or(id, |(_, label)| label).to_owned()
}

/// A model's ID as people say it: `claude-sonnet-5-5` is Sonnet 5.5, and
/// `gpt-5.3-codex` GPT-5.3 Codex.
pub fn model_name(id: &str) -> String {
    if let Some((_, label)) = MODEL_LABELS.iter().find(|(known, _)| *known == id) {
        return (*label).to_owned();
    }
    let id = id.strip_prefix("claude-").unwrap_or(id);
    let id = regex!(r"-([0-9]+)-([0-9]+)(-|$)").replace(id, " $1.$2$3");
    let words = regex!(r"[-\s\u{feff}]+").split(&id).map(|word| {
        if word.get(..3).is_some_and(|w| w.eq_ignore_ascii_case("gpt")) {
            word.to_uppercase()
        } else {
            js::capitalised(word)
        }
    });
    let name = words.collect::<Vec<_>>().join(" ");
    regex!(r"^GPT ([0-9])")
        .replace(&name, "GPT-$1")
        .into_owned()
}

/// A tool call in words, as a person would say what the agent is doing:
/// "Running tests", "Editing auth.ts". Never the raw command line.
pub fn in_words(name: &str, input: &Value) -> String {
    let tool = name.to_lowercase();
    let is = |pattern: &Regex| pattern.is_match(&tool);
    let given = ["file_path", "path", "notebook_path"]
        .iter()
        .map(|key| &input[*key])
        .find(|value| !value.is_null());
    let file = given.and_then(Value::as_str).map_or("", file_of);
    let on_file = |verb: &str, otherwise: &str| match file {
        "" => otherwise.to_owned(),
        file => format!("{verb} {file}"),
    };
    let words = if is(regex!("^(read|notebookread|view)")) {
        return on_file("Reading", "Reading files");
    } else if is(regex!("^write|^create")) {
        return on_file("Writing", "Writing a file");
    } else if is(regex!("^(edit|multiedit|notebookedit|str_replace)")) {
        return on_file("Editing", "Editing a file");
    } else if is(regex!("^(grep|glob|ls|search|find)")) {
        "Searching the code"
    } else if is(regex!("^websearch")) {
        "Searching the web"
    } else if is(regex!("^(webfetch|fetch|browse)")) {
        "Reading a web page"
    } else if is(regex!("^(task|agent|dispatch)")) {
        "Working with a helper agent"
    } else if is(regex!("^(todowrite|todo)")) {
        "Planning"
    } else if is(regex!("^(bash|shell|exec|run|terminal)")) {
        shell_in_words(&js::text(&input["command"]))
    } else {
        name
    };
    words.to_owned()
}

fn file_of(path: &str) -> &str {
    path.split('/')
        .rfind(|part| !part.is_empty())
        .unwrap_or(path)
}

/// What a shell command is for.
fn shell_in_words(command: &str) -> &'static str {
    // The command itself, without the set-up in front of it.
    let parts = regex!(r"&&|;|\|\|").split(command).map(js::trim);
    let steps = parts.filter(|part| {
        !part.is_empty() && !regex!(r"^(cd|export|source|set)(?-u:\b)").is_match(part)
    });
    let steps = steps.collect::<Vec<_>>().join(" ");
    let command = regex!(r"^([0-9A-Za-z_]+=[^\s\u{feff}]+[\s\u{feff}]+)+").replace(&steps, "");
    let has = |pattern: &Regex| pattern.is_match(&command);

    if has(regex!(
        r"(?-u:\b)(test|tests|jest|vitest|pytest|mocha|playwright|cypress)(?-u:\b)|cargo test|go test"
    )) {
        "Running tests"
    } else if has(regex!(
        r"(?-u:\b)(lint|eslint|clippy|prettier|fmt|tsc|typecheck|mypy|ruff)(?-u:\b)"
    )) {
        "Checking the code"
    } else if has(regex!(
        r"(?-u:\b)(build|webpack|bundle|compile|make)(?-u:\b)"
    )) {
        "Building"
    } else if has(regex!(r"(?-u:\b)(install|add|ci)(?-u:\b)"))
        && has(regex!(
            r"(?-u:\b)(npm|pnpm|yarn|bun|pip|cargo|brew|apt|gem|go)(?-u:\b)"
        ))
    {
        "Installing packages"
    } else if has(regex!(r"^git(?-u:\b)|(?-u:\b)gh(?-u:\b)")) {
        if has(regex!(r"(?-u:\b)(commit|push|merge|rebase|pr)(?-u:\b)")) {
            "Committing and pushing"
        } else {
            "Looking at git"
        }
    } else if has(regex!(r"(?-u:\b)(rg|grep|ag|ack|fd)(?-u:\b)")) {
        "Searching the code"
    } else if has(regex!(r"(?-u:\b)(curl|wget|http)(?-u:\b)")) {
        "Calling the network"
    } else if has(regex!(r"(?-u:\b)(dev|serve|start|run)(?-u:\b)"))
        && has(regex!(
            r"(?-u:\b)(npm|pnpm|yarn|bun|cargo|python|node)(?-u:\b)"
        ))
    {
        "Running the app"
    } else if has(regex!(
        r"^(ls|find|cat|head|tail|tree|pwd|wc|file|stat)(?-u:\b)"
    )) {
        "Looking through files"
    } else if has(regex!(r"^(rm|mv|cp|mkdir|touch|chmod)(?-u:\b)")) {
        "Moving files around"
    } else {
        "Running a command"
    }
}

/// A search query without the control characters a shortcut can slip into a
/// field.
pub fn clean_query(query: &str) -> String {
    query.chars().filter(|c| !c.is_ascii_control()).collect()
}
