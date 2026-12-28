//! What the cards say that the chat answers a command with
//! (`staff-message-cards.tsx`).

use serde_json::Value;

use crate::fleet::face::agent_name;

/// The card of an answer.
#[derive(Debug, Clone, PartialEq)]
pub enum Notice {
    Info {
        tone: Tone,
        title: String,
        message: String,
    },
    /// The agent works in another mode from now on.
    Mode { mode: String, note: Option<String> },
    /// How full the chat's context is.
    Context {
        /// How much is used, and of how much: "12k / 200k".
        used: String,
        /// Whole, from 0 to 100.
        percent: f64,
        /// What is left, where it is known.
        free: Option<String>,
    },
    /// What the session and the account used.
    Usage(Vec<UsageSection>),
    /// What there is of the session's.
    List(ListCard),
    /// What isn't committed.
    Diff {
        /// "3 files changed"
        files: String,
        text: String,
    },
    /// The CLAUDE.md files that the agent reads.
    Memory(Vec<MemoryText>),
}

/// A list of what an agent has.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ListCard {
    pub of: ListOf,
    pub title: String,
    pub count: u32,
    pub sections: Vec<ListSection>,
    pub foot: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum), uniffi(name = "ListOf"))]
pub enum ListOf {
    Skills,
    Hooks,
    Commands,
    /// The foot has a legend of the dots after it.
    Servers,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ListSection {
    pub title: String,
    pub rows: Vec<ListRow>,
    /// What it says without any.
    pub empty: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ListRow {
    pub name: String,
    pub badge: Option<String>,
    pub about: Option<String>,
    /// It is of no use now.
    pub is_off: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct MemoryText {
    pub path: String,
    pub scope: String,
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum), uniffi(name = "NoticeTone"))]
pub enum Tone {
    Info,
    Warning,
    Error,
}

/// A part of the card on what was used: names with their values.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsageSection {
    pub title: &'static str,
    pub rows: Vec<(&'static str, String)>,
}

impl Notice {
    /// The card of `kind` over `data`. `None` for one that the native apps
    /// don't draw yet.
    pub fn read(kind: &str, data: &Value) -> Option<Self> {
        let text = |key: &str| data[key].as_str().unwrap_or_default().to_owned();
        Some(match kind {
            "info" => Self::Info {
                tone: match data["tone"].as_str() {
                    Some("error") => Tone::Error,
                    Some("warn") => Tone::Warning,
                    _ => Tone::Info,
                },
                title: text("title"),
                message: text("message"),
            },
            "mode_notice" => Self::Mode {
                mode: text("mode"),
                note: Some(text("note").trim_start().to_owned()).filter(|note| !note.is_empty()),
            },
            "context" => context(data),
            "usage" => Self::Usage(usage(data)),
            "skills" => Self::List(found(ListOf::Skills, data)),
            "hooks" => Self::List(found(ListOf::Hooks, data)),
            "commands" => Self::List(found(ListOf::Commands, data)),
            "mcp" => Self::List(servers(data)),
            "diff" => Self::Diff {
                files: match data["files_changed"].as_u64().unwrap_or_default() {
                    1 => "1 file changed".to_owned(),
                    count => format!("{count} files changed"),
                },
                text: lines_of(data, "diff"),
            },
            "memory" => memory(data),
            _ => return None,
        })
    }
}

fn items<'a>(data: &'a Value, key: &str) -> &'a [Value] {
    data[key].as_array().map_or(&[], Vec::as_slice)
}

/// The text of `key`, if there is any.
fn some(data: &Value, key: &str) -> Option<String> {
    let text = data[key].as_str().filter(|text| !text.is_empty());
    text.map(str::to_owned)
}

/// The text of `key`, whose lines may end as Windows has them.
fn lines_of(data: &Value, key: &str) -> String {
    let text = data[key].as_str().unwrap_or_default();
    text.trim_end().replace('\r', "")
}

/// What an agent found in its folders, by where it comes from.
fn found(of: ListOf, data: &Value) -> ListCard {
    const TIERS: [(&str, &str); 5] = [
        ("bundled", "BUNDLED"),
        ("user", "GLOBAL (~/)"),
        ("project", "PROJECT"),
        ("plugin", "PLUGIN"),
        ("system", "SYSTEM"),
    ];
    let items = items(data, "items");
    let tool = data["provider"].as_str().unwrap_or_default();
    let agent = match agent_name(tool) {
        "" => tool,
        name => name,
    };
    let count = items.len();
    let (title, empty, foot) = match of {
        ListOf::Hooks => (
            "Hooks",
            format!("No lifecycle hooks configured for {agent}."),
            Some(format!(
                "{count} hook {}. Read-only — edit via the provider's settings.json / config.toml.",
                if count == 1 { "handler" } else { "handlers" }
            )),
        ),
        ListOf::Commands => (
            "Commands",
            format!("No custom commands found for {agent}."),
            None,
        ),
        ListOf::Skills | ListOf::Servers => (
            "Skills",
            format!("No skills installed for {agent}."),
            Some(format!(
                "{count} {} discovered. Read-only — edit via the provider's settings file.",
                if count == 1 { "skill" } else { "skills" }
            )),
        ),
    };
    let row = |item: &Value| ListRow {
        name: some(item, "name").unwrap_or_default(),
        badge: None,
        about: some(item, "description").or_else(|| some(item, "path")),
        is_off: false,
    };
    let section = |title: &str, rows| ListSection {
        title: title.to_owned(),
        rows,
        empty: empty.clone(),
    };
    let of_tier = |(tier, title): (&str, &str)| {
        let rows = items.iter().filter(|item| item["source_tier"] == tier);
        section(title, rows.map(row).collect())
    };
    let mut sections: Vec<_> = TIERS.into_iter().map(of_tier).collect();
    // One that nobody knows yet is still there.
    let is_known = |item: &&Value| TIERS.iter().any(|(tier, _)| item["source_tier"] == *tier);
    let others = items.iter().filter(|item| !is_known(item));
    sections.push(section("OTHER", others.map(row).collect()));
    sections.retain(|section| !section.rows.is_empty());
    let is_empty = sections.is_empty();
    if is_empty {
        sections.push(section("NO ITEMS FOUND", Vec::new()));
    }
    ListCard {
        of,
        title: format!("{title} — {agent}"),
        count: count as u32,
        sections,
        foot: foot.filter(|_| !is_empty),
    }
}

fn servers(data: &Value) -> ListCard {
    let servers = items(data, "servers");
    let row = |server: &Value| {
        let status = server["status"].as_str().unwrap_or_default();
        let badge = match status {
            "connected" => Some("connected"),
            "auth_needed" => Some("needs auth"),
            "failed" => Some("failed"),
            "checking" => Some("checking…"),
            _ => None,
        };
        let tools = server["tool_count"].as_u64().unwrap_or_default();
        let tools = (status == "connected").then(|| match tools {
            1 => "1 tool".to_owned(),
            count => format!("{count} tools"),
        });
        ListRow {
            name: some(server, "name").unwrap_or_default(),
            badge: badge.map(str::to_owned),
            about: some(server, "error").or(tools),
            is_off: status == "failed",
        }
    };
    let connected = |server: &&Value| server["status"] == "connected";
    let connected = servers.iter().filter(connected).count();
    ListCard {
        of: ListOf::Servers,
        title: "MCP servers".to_owned(),
        count: servers.len() as u32,
        sections: vec![ListSection {
            title: "SERVERS".to_owned(),
            rows: servers.iter().map(row).collect(),
            empty: "No MCP servers configured.".to_owned(),
        }],
        foot: (!servers.is_empty()).then(|| format!("{connected} / {} connected.", servers.len())),
    }
}

fn memory(data: &Value) -> Notice {
    let file = |file: &Value| MemoryText {
        path: some(file, "path").unwrap_or_default(),
        scope: some(file, "scope").unwrap_or_default().to_uppercase(),
        text: lines_of(file, "content"),
    };
    let files: Vec<_> = items(data, "files").iter().map(file).collect();
    if files.is_empty() {
        return Notice::Info {
            tone: Tone::Info,
            title: "No memory files".to_owned(),
            message: "No CLAUDE.md found in the project or your home directory.".to_owned(),
        };
    }
    Notice::Memory(files)
}

fn context(data: &Value) -> Notice {
    let count = |key: &str| data[key].as_f64().unwrap_or_default();
    let (used, most) = (count("used_tokens"), count("max_tokens"));
    let is_known = most > 0.0;
    Notice::Context {
        used: if is_known {
            format!("{} / {}", thousands(used), thousands(most))
        } else {
            thousands(used)
        },
        percent: count("percent").round().clamp(0.0, 100.0),
        free: is_known.then(|| thousands((most - used).max(0.0))),
    }
}

/// A count of tokens as the card writes it.
fn thousands(count: f64) -> String {
    if count >= 10_000.0 {
        format!("{:.0}k", count / 1000.0)
    } else if count >= 1000.0 {
        format!("{:.1}k", count / 1000.0)
    } else {
        count.to_string()
    }
}

fn usage(data: &Value) -> Vec<UsageSection> {
    let cost = |key: &str| {
        data[key]
            .as_f64()
            .map_or_else(|| "—".to_owned(), |cost| format!("${cost:.4}"))
    };
    let mut session = vec![
        ("Cost", cost("session_cost_usd")),
        ("Input tokens", grouped(&data["session_input_tokens"])),
        ("Output tokens", grouped(&data["session_output_tokens"])),
    ];
    if let Some(model) = data["model"].as_str().filter(|model| !model.is_empty()) {
        session.push(("Model", model.to_owned()));
    }
    let account = vec![
        ("Cost", cost("account_cost_usd")),
        ("Messages", grouped(&data["account_messages"])),
        ("Sessions", grouped(&data["account_sessions"])),
    ];
    [("THIS SESSION", session), ("ACCOUNT TOTAL", account)]
        .map(|(title, rows)| UsageSection { title, rows })
        .into()
}

/// A number with its thousands apart, or a dash for one that isn't known.
fn grouped(value: &Value) -> String {
    let Some(count) = value.as_i64() else {
        return "—".to_owned();
    };
    let digits = count.unsigned_abs().to_string();
    let mut all = String::new();
    for (nth, digit) in digits.chars().enumerate() {
        if nth > 0 && (digits.len() - nth).is_multiple_of(3) {
            all.push(',');
        }
        all.push(digit);
    }
    all
}
