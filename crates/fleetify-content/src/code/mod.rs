//! Code in the colours of its language (`lib/shiki.ts`).
//!
//! What today's app does with Shiki, with the same grammars and themes: they are
//! in `assets/code.json.gz`, which `scripts/native/code-grammars.mjs` makes.

mod editor;
mod grammar;
mod lines;
mod selector;
mod theme;

use std::collections::HashMap;
use std::io::Read as _;
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use std::time::{Duration, Instant};

use flate2::read::GzDecoder;
use serde::Deserialize;
use serde_json::Value;

use self::grammar::Grammar;
use self::lines::Lines;
use self::theme::{Painter, Theme, BOLD, ITALIC, STRUCK, UNDERLINE};

/// Longer texts stay as they are: nobody reads them to the end.
const LONGEST: usize = 400_000;
/// Longer lines too, such as those of a minified file.
const LONGEST_LINE: usize = 20_000;
/// How long the colours of a text may take. The rest of it has none then.
const PATIENCE: Duration = Duration::from_secs(4);

/// A part of a line that looks alike.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stretch {
    /// Where it ends, in bytes from the start of the line.
    pub end: usize,
    /// `0xrrggbb`
    pub color: u32,
    pub is_bold: bool,
    pub is_italic: bool,
    pub is_underlined: bool,
    pub is_struck: bool,
}

#[derive(Deserialize)]
struct Library {
    grammars: Vec<Value>,
    dark: Theme,
    light: Theme,
}

impl Library {
    fn of_scope(&'static self, scope: &str) -> Option<&'static Value> {
        let mut all = self.grammars.iter();
        all.find(|grammar| grammar["scopeName"] == scope)
    }

    fn of_name(&'static self, name: &str) -> Option<&'static Value> {
        let has = |grammar: &&Value| {
            let aliases = grammar["aliases"].as_array().into_iter().flatten();
            grammar["name"] == name || aliases.into_iter().any(|alias| alias == name)
        };
        self.grammars.iter().find(has)
    }
}

static LIBRARY: LazyLock<Library> = LazyLock::new(|| {
    let mut text = Vec::new();
    let packed: &[u8] = include_bytes!("../../assets/code.json.gz");
    GzDecoder::new(packed)
        .read_to_end(&mut text)
        .expect("the file is packed whole");
    serde_json::from_slice(&text).expect("the file has grammars and themes")
});

static EDITOR: LazyLock<[Theme; 2]> = LazyLock::new(|| [false, true].map(editor::theme));

type Grammars = Mutex<HashMap<&'static str, Arc<Mutex<Grammar>>>>;

/// The grammars that were used, which are slow to make ready.
static GRAMMARS: LazyLock<Grammars> = LazyLock::new(Mutex::default);

/// The colours of `text` in `language`, by line. Nothing for a language that
/// isn't known, or a text that is too long. It takes a while: not for the
/// window's thread.
pub fn colors(text: &str, language: &str, is_dark: bool) -> Option<Vec<Vec<Stretch>>> {
    let theme = if is_dark {
        &LIBRARY.dark
    } else {
        &LIBRARY.light
    };
    paint(text, language, theme)
}

/// The same in the colours of the editor.
pub fn editor_colors(text: &str, language: &str, is_dark: bool) -> Option<Vec<Vec<Stretch>>> {
    paint(text, language, &EDITOR[usize::from(is_dark)])
}

fn paint(text: &str, language: &str, theme: &Theme) -> Option<Vec<Vec<Stretch>>> {
    if text.len() > LONGEST {
        return None;
    }
    let own = LIBRARY.of_name(&language.to_lowercase())?;
    let name = own["name"].as_str()?;
    let grammar = {
        let mut grammars = GRAMMARS.lock().unwrap_or_else(PoisonError::into_inner);
        let made = || Arc::new(Mutex::new(Grammar::new(&LIBRARY, own)));
        grammars.entry(name).or_insert_with(made).clone()
    };
    let mut grammar = grammar.lock().unwrap_or_else(PoisonError::into_inner);
    let mut painter = Painter::new(theme);
    let until = Instant::now() + PATIENCE;
    let mut lines = Lines::new(&mut grammar, &mut painter, until);
    let mut colored = Vec::new();
    for line in text.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if line.len() > LONGEST_LINE {
            colored.push(Vec::new());
            continue;
        }
        let Some(stretches) = lines.go_on(&format!("{line}\n")) else {
            break;
        };
        let mut done = 0;
        let stretches = stretches.into_iter().filter_map(|(end, style)| {
            let end = end.min(line.len());
            let is_empty = end <= done;
            done = done.max(end);
            (!is_empty).then_some(Stretch {
                end,
                color: style.color,
                is_bold: style.font & BOLD != 0,
                is_italic: style.font & ITALIC != 0,
                is_underlined: style.font & UNDERLINE != 0,
                is_struck: style.font & STRUCK != 0,
            })
        });
        colored.push(stretches.collect());
    }
    Some(colored)
}

/// The language of the file at `path`, by its name.
pub fn language_of(path: &str) -> &'static str {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    let name = name.to_lowercase();
    if name == "dockerfile" || name.starts_with("dockerfile.") {
        return "dockerfile";
    }
    let ending = name.rsplit_once('.').map_or("", |(_, ending)| ending);
    match ending {
        "ts" => "typescript",
        "tsx" => "tsx",
        "js" | "mjs" | "cjs" => "javascript",
        "jsx" => "jsx",
        "py" | "pyi" => "python",
        "rs" => "rust",
        "go" => "go",
        "rb" => "ruby",
        "java" => "java",
        "kt" | "kts" => "kotlin",
        "swift" => "swift",
        "c" | "h" => "c",
        "cpp" | "cc" | "hpp" | "hh" | "cxx" => "cpp",
        "cs" => "csharp",
        "php" => "php",
        "sh" | "bash" | "zsh" => "shell",
        "json" => "json",
        "json5" => "json5",
        "jsonc" => "jsonc",
        "yaml" | "yml" => "yaml",
        "toml" => "toml",
        "md" => "markdown",
        "mdx" => "mdx",
        "css" => "css",
        "scss" => "scss",
        "html" | "htm" => "html",
        "xml" | "svg" => "xml",
        "sql" => "sql",
        "graphql" | "gql" => "graphql",
        "vue" => "vue",
        "svelte" => "svelte",
        "ini" | "conf" | "cfg" => "ini",
        "lua" => "lua",
        _ => "text",
    }
}
