//! The colours that the editor of files has, which are others than those of
//! code in a chat (`workspace/panes/files-editor.tsx`): keywords violet, control
//! flow blue, strings green, numbers amber, comments grey.

use super::theme::{Rule, Theme};

/// In the dark theme, in the light one, how it is set, and for which scopes.
type Colored = (
    &'static str,
    &'static str,
    &'static str,
    &'static [&'static str],
);

const TEXT: (&str, &str) = ("#f0f0f0", "#111111");

const RULES: &[Colored] = &[
    (
        "#9aa0a8",
        "#57606a",
        "",
        &["keyword.operator", "punctuation", "meta.brace"],
    ),
    (
        "#c4a1ff",
        "#7c3aed",
        "",
        &[
            "keyword",
            "storage",
            "keyword.operator.expression",
            "keyword.operator.new",
            "keyword.operator.word",
            "keyword.operator.logical.python",
            "keyword.operator.type",
        ],
    ),
    ("#7fb4ff", "#1d63d8", "", &["keyword.control"]),
    (
        "#b5d98a",
        "#2f7d32",
        "",
        &[
            "string",
            "constant.character",
            "punctuation.definition.string",
            "markup.underline.link",
        ],
    ),
    (
        "#f2b97a",
        "#b45309",
        "",
        &["constant.numeric", "constant.language", "support.constant"],
    ),
    (
        "#82b8ff",
        "#1f5fbf",
        "",
        &["entity.name.function", "support.function", "support.macro"],
    ),
    (
        "#79d4c8",
        "#0f766e",
        "",
        &[
            "entity.name.type",
            "entity.name.class",
            "entity.name.namespace",
            "entity.other.inherited-class",
            "support.type",
            "support.class",
            "variable.language",
        ],
    ),
    (
        "#e6e6e6",
        "#24292f",
        "",
        &[
            "variable.other.property",
            "variable.other.object.property",
            "support.type.property-name",
            "support.variable.property",
            "entity.other.attribute-name",
            "meta.object-literal.key",
            "entity.name.tag.yaml",
        ],
    ),
    (
        "#6b6f76",
        "#8b949e",
        "",
        &["comment", "punctuation.definition.comment"],
    ),
    (
        "#ff9b8f",
        "#c2410c",
        "",
        &["entity.name.tag", "punctuation.definition.tag"],
    ),
    (
        "#82b8ff",
        "#1f5fbf",
        "bold",
        &[
            "markup.heading",
            "entity.name.section",
            "punctuation.definition.heading",
        ],
    ),
    ("#7fb4ff", "#1d63d8", "underline", &["string.other.link"]),
    ("#ff5f57", "#ff5f57", "", &["invalid"]),
    // What comes from elsewhere has only its place coloured.
    ("#7fb4ff", "#1d63d8", "", &["meta.use keyword.other"]),
    (TEXT.0, TEXT.1, "", &["meta.use entity.name.type"]),
];

pub(super) fn theme(is_dark: bool) -> Theme {
    let rules = RULES.iter().map(|(dark, light, font, scopes)| {
        let color = if is_dark { dark } else { light };
        Rule::new(scopes, Some(color), (!font.is_empty()).then_some(font))
    });
    let set = [("markup.bold", "bold"), ("markup.italic", "italic")];
    let set = set.map(|(scope, font)| Rule::new(&[scope], None, Some(font)));
    let foreground = if is_dark { TEXT.0 } else { TEXT.1 };
    Theme::new(foreground, rules.chain(set).collect())
}
