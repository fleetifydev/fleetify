//! What a tool was given and what it answered, for the card of its call.

use fleetify_viewmodel::steps::detail::{picture_of, worth_showing, FileLines};
use fleetify_viewmodel::steps::{self, short_path, shorten_paths, without_wrapper};
use serde_json::Value;

/// The most of an answer that shows.
const ANSWER: usize = 4000;
/// The most of what an agent was told that shows.
const TOLD: usize = 240;

/// What is in the card of a call. An empty `output` has no place in it.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum StepDetail {
    /// A command and what it wrote.
    Terminal {
        command: String,
        output: String,
        failed: bool,
        /// The two together, to copy.
        whole: String,
    },
    /// What a file's change took out and wrote.
    Change {
        file: FileName,
        removed: Vec<String>,
        added: Vec<String>,
        /// All of it, to copy.
        whole: String,
    },
    /// What was read of a file.
    Read {
        file: FileName,
        /// The number of each line, empty for one without. `None` when they
        /// have none.
        numbers: Option<Vec<String>>,
        lines: Vec<String>,
    },
    /// An image that was read, as a `data:` URL.
    Picture { file: FileName, address: String },
    /// Something else done with a file.
    File { file: FileName, output: String },
    Search {
        pattern: String,
        /// Where.
        place: Option<String>,
        output: String,
    },
    /// What an agent, or a tool, was told in words.
    Told { text: String, output: String },
    /// The rest of the input, as JSON. `None` when it says nothing.
    Input {
        json: Option<String>,
        output: String,
    },
}

/// A file, to open it by.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FileName {
    pub path: String,
    /// The last folders, with a slash at the end.
    pub folder: String,
    pub name: String,
}

impl FileName {
    fn of(path: String) -> Self {
        let (folder, name) = short_path(&path);
        Self { path, folder, name }
    }
}

impl StepDetail {
    /// Of a call of `tool`. `result` is its answer and whether it failed.
    pub(super) fn of(tool: &str, input: &Value, result: Option<(&str, bool)>) -> Self {
        let given = |key: &str| input.get(key).map(steps::text_of);
        let (output, failed) = result.unwrap_or(("", false));
        if let ("Bash", Some(command)) = (tool, given("command")) {
            let live = input["_output"].as_str().unwrap_or_default().trim();
            let output = match output.trim() {
                "" => live,
                output => output,
            };
            let command = shorten_paths(without_wrapper(&command));
            let output = shorten_paths(output);
            let whole = if output.is_empty() {
                format!("$ {command}")
            } else {
                format!("$ {command}\n\n{output}")
            };
            return Self::Terminal {
                command,
                output,
                failed,
                whole,
            };
        }
        if let ("Edit" | "Write" | "MultiEdit", Some(path)) = (tool, given("file_path")) {
            let old = given("old_string").unwrap_or_default();
            let new = given("new_string").or_else(|| given("content"));
            return Self::change(path, &old, &new.unwrap_or_default());
        }
        let picture = picture_of(output);
        let output = match picture {
            Some(_) => String::new(),
            None => shorten_paths(output.trim()),
        };
        let start = |text: &str, most: usize| text.chars().take(most).collect::<String>();
        if let Some(path) = given("file_path") {
            let file = FileName::of(path);
            if let Some(address) = picture {
                return Self::Picture { file, address };
            }
            return match tool {
                "Read" | "View" | "NotebookRead" if !output.is_empty() => {
                    let FileLines { numbers, lines } = FileLines::read(&output);
                    let owned = |texts: Vec<&str>| texts.into_iter().map(str::to_owned).collect();
                    Self::Read {
                        file,
                        numbers: numbers.map(owned),
                        lines: owned(lines),
                    }
                }
                _ => Self::File {
                    file,
                    output: start(&output, ANSWER),
                },
            };
        }
        let output = start(&output, ANSWER);
        if let Some(pattern) = given("pattern") {
            let place = input.get("path").filter(|path| !path.is_null());
            return Self::Search {
                pattern,
                place: place.map(|path| shorten_paths(&steps::text_of(path))),
                output,
            };
        }
        if let Some(text) = given("description").or_else(|| given("prompt")) {
            return Self::Told {
                text: start(&text, TOLD),
                output,
            };
        }
        let left = worth_showing(input);
        Self::Input {
            json: (!left.is_empty())
                .then(|| serde_json::to_string_pretty(&left).unwrap_or_default()),
            output,
        }
    }

    fn change(path: String, old: &str, new: &str) -> Self {
        let lines = |text: &str| -> Vec<String> {
            if text.is_empty() {
                Vec::new()
            } else {
                text.split('\n').map(str::to_owned).collect()
            }
        };
        let (removed, added) = (lines(old), lines(new));
        let whole: Vec<_> = removed
            .iter()
            .map(|line| format!("- {line}"))
            .chain(added.iter().map(|line| format!("+ {line}")))
            .collect();
        Self::Change {
            file: FileName::of(path),
            removed,
            added,
            whole: whole.join("\n"),
        }
    }
}
