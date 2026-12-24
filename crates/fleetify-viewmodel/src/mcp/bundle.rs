//! What an MCP bundle is, and what it wants to be told
//! (`settings/mcpb-install-dialog.tsx`).

use fleetify_client::protocol::McpBundle;
use serde_json::{Number, Value};

use crate::js::{text, trim};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingKind {
    Text,
    Number,
    YesOrNo,
}

/// Something that a bundle wants to be told.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Setting {
    pub key: String,
    pub title: String,
    pub about: Option<String>,
    pub kind: SettingKind,
    pub is_required: bool,
    pub is_secret: bool,
    /// What its field shows while it is empty.
    pub hint: String,
    /// What it is unless the user says otherwise, for a yes or no.
    pub is_on: bool,
}

/// What `bundle` wants to be told, in its maker's order.
pub fn settings(bundle: &McpBundle) -> Vec<Setting> {
    let settings = bundle.user_config.as_object().into_iter().flatten();
    settings
        .map(|(key, setting)| {
            let kind = setting["type"].as_str().unwrap_or_default();
            let some = |name| Some(text(&setting[name])).filter(|text| !text.is_empty());
            Setting {
                key: key.clone(),
                title: some("title").unwrap_or_else(|| key.clone()),
                about: some("description"),
                kind: match kind {
                    "boolean" => SettingKind::YesOrNo,
                    "number" => SettingKind::Number,
                    _ => SettingKind::Text,
                },
                is_required: setting["required"] == true,
                is_secret: setting["sensitive"] == true,
                hint: match kind {
                    "directory" => "A folder path".to_owned(),
                    "file" => "A file path".to_owned(),
                    _ => text(&setting["default"]),
                },
                is_on: setting["default"] == true,
            }
        })
        .collect()
}

impl Setting {
    /// What was typed, as the bundle takes it. Nothing keeps to its default.
    ///
    /// # Errors
    ///
    /// What to say of a number that is none.
    pub fn value(&self, typed: &str) -> Result<Option<Value>, String> {
        let number = trim(typed);
        if typed.is_empty() || self.kind == SettingKind::Number && number.is_empty() {
            return Ok(None);
        }
        if self.kind != SettingKind::Number {
            return Ok(Some(typed.into()));
        }
        let whole = number.parse::<i64>().ok().map(Number::from);
        let read = whole.or_else(|| Number::from_f64(number.parse().ok()?));
        read.map(|number| Some(number.into()))
            .ok_or_else(|| format!("{} has to be a number", self.title))
    }
}

/// What installing `bundle` does.
pub fn about(bundle: &McpBundle) -> String {
    let kind = bundle.server_type.as_deref().unwrap_or_default();
    let kind = if kind.is_empty() {
        String::new()
    } else {
        format!(" ({kind})")
    };
    let tools = match bundle.tools.as_array().map_or(0, Vec::len) {
        0 => String::new(),
        count => format!(" {count} tools."),
    };
    format!(
        "Runs on this computer as the server “{}”{kind}, for every agent.{tools}",
        bundle.server_name
    )
}
