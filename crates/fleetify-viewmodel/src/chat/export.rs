//! A session's conversation as a file to keep or to pass on
//! (`lib/export-chat.ts`).

use std::collections::HashSet;
use std::fmt::Write as _;
use std::sync::Arc;

use fleetify_client::protocol::Session;
use fleetify_client::{Client, ClientError};
use serde::Serialize;

use super::context::Rows;
use super::message::{Block, Message, Role};
use super::vm::{fetch, now};
use crate::clock;

/// How many messages are asked for at once: the most that the backend gives.
const PAGE: u32 = 200;
/// How long a tool's answer may be in Markdown.
const MOST: usize = 4000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Markdown,
    Json,
}

/// What the file for the session with `title` is called, unless the user says
/// otherwise.
pub fn file_name(title: &str, format: Format) -> String {
    const LONGEST: usize = 60;
    let title = title.to_lowercase();
    let parts =
        title.split(|letter: char| !letter.is_ascii_lowercase() && !letter.is_ascii_digit());
    let parts: Vec<_> = parts.filter(|part| !part.is_empty()).collect();
    let mut name = parts.join("-");
    // Each letter in it is a byte.
    name.truncate(LONGEST);
    if name.is_empty() {
        name.push_str("chat");
    }
    let day: String = clock::text(now()).chars().take(10).collect();
    let end = match format {
        Format::Markdown => "md",
        Format::Json => "json",
    };
    format!("{name}-{day}.{end}")
}

/// The whole conversation of `session`, as far as it is stored.
///
/// # Errors
///
/// When the backend doesn't give all of it.
pub async fn export(
    client: &Client,
    session: &Session,
    format: Format,
) -> Result<String, ClientError> {
    let messages = all(client, session).await?;
    let at = clock::text(now());
    Ok(match format {
        Format::Markdown => markdown(&session.title, &messages, &at),
        Format::Json => json(session, &messages, &at),
    })
}

/// All messages, oldest first.
async fn all(client: &Client, session: &Session) -> Result<Vec<Arc<Message>>, ClientError> {
    let mut pages = Vec::new();
    let mut seen = HashSet::new();
    let mut before: Option<String> = None;
    loop {
        let rows = client.messages(&session.id, PAGE, before.as_deref());
        let mut page = rows.await?;
        let oldest = page.first().map(|row| row.timestamp.clone());
        let is_last = page.len() < PAGE as usize;
        page.retain(|row| seen.insert(row.id.clone()));
        let has_new = !page.is_empty();
        pages.push(page);
        let Some(oldest) = oldest.filter(|_| !is_last) else {
            break;
        };
        // Those of an imported conversation often share a time, and a page may
        // end among them. Times are compared as text: this one is right after
        // `oldest`, so that the rest of them come too.
        let with_oldest = format!("{oldest}~");
        let next = if has_new { with_oldest } else { oldest };
        if before.as_ref() == Some(&next) {
            break;
        }
        before = Some(next);
    }
    let rows = pages.into_iter().rev().flatten();
    let messages: Vec<_> = rows.map(|row| Arc::new(Message::stored(row))).collect();
    let is_with_agent = session.claude_session_id.as_ref();
    if messages.is_empty() && is_with_agent.is_some_and(|id| !id.is_empty()) {
        // Only its agent kept them, as for a chat that is opened.
        return fetch(client, &session.id, Rows::AgentHistory).await;
    }
    Ok(messages)
}

fn markdown(title: &str, messages: &[Arc<Message>], at: &str) -> String {
    let mut out = vec![
        format!("# {title}"),
        String::new(),
        format!("_Exported {at}_"),
        String::new(),
    ];
    for message in messages {
        let mut head = format!("## {}", said_by(message.role));
        if let Some(at) = clock::parse(&message.timestamp) {
            let _ = write!(head, " — {}", clock::text(at));
        }
        out.extend(["---".into(), String::new(), head, String::new()]);
        for block in &message.content {
            write_block(block, &mut out);
        }
    }
    out.join("\n")
}

fn said_by(role: Role) -> &'static str {
    match role {
        Role::User => "User",
        Role::Assistant => "Assistant",
        Role::System => "System",
    }
}

/// Writes what can be read as text. The rest is only in the JSON.
fn write_block(block: &Block, out: &mut Vec<String>) {
    match block {
        Block::Text { text } => out.push(text.trim().to_owned()),
        Block::Thinking { text, .. } => out.push(format!("> {}", text.replace('\n', "\n> "))),
        Block::ToolUse {
            tool_name, input, ..
        } => {
            let input = serde_json::to_string_pretty(input).unwrap_or_default();
            out.extend([format!("**→ {tool_name}**"), String::new()]);
            out.push(fenced(&input, "json"));
        }
        Block::ToolResult {
            output, is_error, ..
        } => {
            let label = if *is_error {
                "**Result (error)**"
            } else {
                "**Result**"
            };
            out.extend([label.to_owned(), String::new()]);
            let output: String = output.chars().take(MOST).collect();
            out.push(fenced(&output, ""));
        }
        Block::DispatchResult {
            agent_name,
            task,
            success,
            summary,
            ..
        } => {
            let ended = if *success { "ok" } else { "failed" };
            out.extend([
                format!("**Dispatch → {agent_name}** ({ended})"),
                String::new(),
                format!("Task: {task}"),
                String::new(),
                summary.clone(),
            ]);
        }
        _ => return,
    }
    out.push(String::new());
}

/// `text` as code. What fences its own code doesn't end it.
fn fenced(text: &str, language: &str) -> String {
    let mut longest = 0;
    let mut ticks = 0;
    for letter in text.chars() {
        ticks = if letter == '`' { ticks + 1 } else { 0 };
        longest = longest.max(ticks);
    }
    let fence = "`".repeat(3.max(longest + 1));
    format!("{fence}{language}\n{text}\n{fence}")
}

fn json(session: &Session, messages: &[Arc<Message>], at: &str) -> String {
    #[derive(Serialize)]
    struct Whose<'a> {
        id: &'a str,
        title: &'a str,
    }
    #[derive(Serialize)]
    struct Copy<'a> {
        session: Whose<'a>,
        exported_at: &'a str,
        message_count: usize,
        messages: &'a [Arc<Message>],
    }
    let copy = Copy {
        session: Whose {
            id: &session.id,
            title: &session.title,
        },
        exported_at: at,
        message_count: messages.len(),
        messages,
    };
    serde_json::to_string_pretty(&copy).unwrap_or_default()
}
