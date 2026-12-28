//! The slash commands the app answers itself (`handleSlashIntent` in
//! `chat-input.tsx`, `lib/mode-commands.ts`). No agent gets them.

use fleetify_client::protocol::{
    AgentItem, ClaudeFile, McpProbe, McpServer, McpStatus, Session, SessionChange,
};
use fleetify_client::{Client, ClientError};
use serde_json::{json, Value};

use super::message::Block;
use crate::agents::modes::{is_allowed, permission_of, Preset};
use crate::agents::Lineup;
use crate::js;
use crate::workspace::changes::Place;

/// What a message that is one of these commands asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Order {
    /// The model picker.
    Models,
    /// The tips and shortcuts.
    Help,
    /// The saved prompts, or the one of this name.
    Prompts(String),
    /// How full the context is.
    Context,
    /// What the session and the account have used.
    Usage,
    /// A list of the session's: its skills, hooks, commands, changes, memory
    /// files or servers.
    List(&'static str),
    /// Another level of effort. Empty to ask which there are.
    Effort(String),
    /// Another mode, by its ID. Empty to ask which there are.
    Permissions(String),
    Mode(Preset),
}

/// How many letters of a diff the chat shows.
const MOST_OF_DIFF: usize = 100_000;
/// The levels `/effort` knows.
const EFFORTS: [&str; 6] = ["low", "medium", "high", "extra_high", "max", "ultra_code"];
/// The modes `/permissions` knows.
const MODES: [&str; 5] = [
    "default",
    "acceptEdits",
    "plan",
    "auto",
    "bypassPermissions",
];

/// The command `text` is, if it is one of these.
pub fn order(text: &str) -> Option<Order> {
    let text = js::trim(text);
    let end = text.find(js::is_space).unwrap_or(text.len());
    let (name, rest) = text.split_at(end);
    let rest = js::trim(rest);
    Some(match name {
        "/model" => Order::Models,
        "/help" => Order::Help,
        "/prompts" => Order::Prompts(rest.to_owned()),
        "/skills" => Order::List("skills"),
        "/hooks" => Order::List("hooks"),
        "/commands" => Order::List("commands"),
        "/diff" => Order::List("diff"),
        "/memory" => Order::List("memory"),
        "/mcp" => Order::List("mcp"),
        "/context" => Order::Context,
        "/usage" => Order::Usage,
        "/effort" => Order::Effort(rest.to_lowercase()),
        "/permissions" => Order::Permissions(rest.to_owned()),
        "/plan" => Order::Mode(Preset::Plan),
        "/yolo" => Order::Mode(Preset::Yolo),
        _ => return None,
    })
}

/// How a notice is marked.
#[derive(Debug, Clone, Copy)]
enum Tone {
    Info,
    Warn,
    Error,
}

/// What the chat answers: at once, or once `change` is made.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Reply {
    pub change: Option<SessionChange>,
    pub card: Block,
}

impl Reply {
    fn plain(card: Block) -> Self {
        Self { change: None, card }
    }
}

/// How full the chat's context is.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Context {
    pub used: u64,
    pub most: u64,
}

impl Context {
    /// In whole percent.
    pub fn percent(self) -> u64 {
        if self.most == 0 {
            return 0;
        }
        (self.used as f64 / self.most as f64 * 100.0).round() as u64
    }

    /// In a few letters: `45k of 200k`.
    pub fn words(self) -> String {
        format!("{} of {}", tokens(self.used), tokens(self.most))
    }
}

/// A count of tokens in a few letters: `1.2M`, `45k`.
fn tokens(count: u64) -> String {
    const MILLION: u64 = 1_000_000;
    match count {
        MILLION.. if count.is_multiple_of(MILLION) => format!("{}M", count / MILLION),
        MILLION.. => format!("{:.1}M", count as f64 / MILLION as f64),
        1000.. => format!("{}k", (count + 500) / 1000),
        _ => count.to_string(),
    }
}

/// The answer to an order that needs nothing from the backend but a change.
pub(super) fn reply(
    order: &Order,
    session: &Session,
    lineup: &Lineup,
    context: Context,
) -> Option<Reply> {
    Some(match order {
        Order::Context => Reply::plain(card(
            "context",
            json!({
                "used_tokens": context.used,
                "max_tokens": context.most,
                "percent": context.percent(),
            }),
        )),
        Order::Effort(level) => effort(level, session),
        Order::Permissions(mode) => permissions(mode, session, lineup),
        Order::Mode(preset) => mode(*preset, session, lineup),
        Order::Usage | Order::List(_) | Order::Models | Order::Help | Order::Prompts(_) => {
            return None
        }
    })
}

fn effort(level: &str, session: &Session) -> Reply {
    if level.is_empty() {
        let now = session.effort.as_deref().unwrap_or("high");
        let all = EFFORTS.join("|");
        let usage = format!("Usage: /effort <{all}>. Current: {now}.");
        return Reply::plain(notice("Effort", &usage, Tone::Info));
    }
    if !EFFORTS.contains(&level) {
        let all = format!("Pick one of: {}.", EFFORTS.join(", "));
        return Reply::plain(notice("Unknown effort", &all, Tone::Warn));
    }
    let set = format!("Reasoning effort set to {level}. Takes effect on the next turn.");
    Reply {
        change: Some(SessionChange {
            effort: Some(level.to_owned()),
            ..SessionChange::default()
        }),
        card: notice("Effort updated", &set, Tone::Info),
    }
}

fn permissions(mode: &str, session: &Session, lineup: &Lineup) -> Reply {
    if mode.is_empty() {
        let usage = format!("Usage: /permissions <{}>.", MODES.join("|"));
        return Reply::plain(notice("Permissions", &usage, Tone::Info));
    }
    if !MODES.contains(&mode) {
        let all = format!("Pick one of: {}.", MODES.join(", "));
        return Reply::plain(notice("Unknown mode", &all, Tone::Warn));
    }
    if !is_allowed(mode, lineup.bypass_allowed) {
        return bypass_is_off();
    }
    let mut set = format!("Mode set to {mode}.");
    if session.tool == "codex-cli" {
        set +=
            " Codex picks this up on the next spawn — stop and restart the session to apply now.";
    }
    Reply {
        change: Some(SessionChange {
            permission_mode: Some(mode.to_owned()),
            ..SessionChange::default()
        }),
        card: notice("Permissions updated", &set, Tone::Info),
    }
}

fn mode(preset: Preset, session: &Session, lineup: &Lineup) -> Reply {
    if preset == Preset::Yolo && !lineup.bypass_allowed {
        return bypass_is_off();
    }
    let permission = permission_of(&lineup.agents, &session.tool);
    let (shown, name) = match preset {
        Preset::Plan => ("Plan", "plan"),
        Preset::Yolo => ("YOLO", "yolo"),
    };
    let Some(setting) = permission.preset(preset) else {
        let title = match preset {
            Preset::Plan => "No plan mode",
            Preset::Yolo => "No YOLO mode",
        };
        let why = format!("{} doesn't expose a {name} mode.", session.tool);
        return Reply::plain(notice(title, &why, Tone::Warn));
    };
    let respawns = session.tool == "codex-cli";
    let note = respawns.then_some("Applies on the next spawn — restart the session to apply now.");
    Reply {
        change: Some(SessionChange {
            permission_mode: Some(setting.mode),
            sandbox: setting.sandbox.map(Some),
            ..SessionChange::default()
        }),
        card: card("mode_notice", json!({ "mode": shown, "note": note })),
    }
}

fn bypass_is_off() -> Reply {
    Reply::plain(notice(
        "Bypass permissions is off",
        "Allow it in Settings → General → Permissions first. In that mode the agent runs commands \
         without asking.",
        Tone::Warn,
    ))
}

/// What `session` and the account have used, as far as the backend knows.
pub(super) async fn usage(client: &Client, session: &str) -> Block {
    let (all, own) = futures_util::future::join(client.usage(), client.usage_of(session)).await;
    let (all, own) = (all.unwrap_or_default(), own.unwrap_or_default());
    let own = &own[session];
    let number = |from: &Value, key: &str| from[key].is_number().then(|| from[key].clone());
    let data = json!({
        "session_cost_usd": number(own, "cost_usd").or_else(|| number(own, "total_cost_usd")),
        "session_input_tokens": number(own, "input_tokens"),
        "session_output_tokens": number(own, "output_tokens"),
        "account_cost_usd": number(&all, "total_cost_usd"),
        "account_messages": number(&all, "total_messages"),
        "account_sessions": number(&all, "total_sessions"),
        "model": own["last_model"].as_str(),
    });
    card("usage", data)
}

/// The card with what there is of `what` in `session`.
pub(super) async fn list(client: &Client, session: &Session, what: &'static str) -> Block {
    if session.exec_mode == "ssh" && !matches!(what, "mcp" | "diff") {
        // The backend would answer for this computer.
        let of_it = if what == "memory" {
            "memory files"
        } else {
            what
        };
        return notice(
            "This session works on a server",
            &format!(
                "Its {of_it} are on that server, and Fleetify only finds those on this computer."
            ),
            Tone::Info,
        );
    }
    let data = match what {
        "mcp" => servers(client).await,
        "diff" => return changes(client, session).await,
        "memory" => client.memory_files(&session.id).await.map(|files| {
            let file = |file: ClaudeFile| {
                json!({ "path": file.path, "scope": file.scope, "content": file.content })
            };
            json!({ "files": files.into_iter().map(file).collect::<Vec<_>>() })
        }),
        _ => client.agent_items(&session.id, what).await.map(|items| {
            let item = |item: AgentItem| {
                json!({
                    "name": match item.namespace.filter(|space| !space.is_empty()) {
                        Some(space) => format!("{space}:{}", item.name),
                        None => item.name,
                    },
                    "source_tier": item.source_tier,
                    "path": item.path,
                    "description": item.description,
                })
            };
            let items: Vec<_> = items.into_iter().map(item).collect();
            json!({ "items": items, "provider": session.tool })
        }),
    };
    match data {
        Ok(data) => card(what, data),
        Err(why) => notice("Request failed", &why.to_string(), Tone::Error),
    }
}

/// The MCP servers, as they were found when they were looked at last.
async fn servers(client: &Client) -> Result<Value, ClientError> {
    let mut servers = client.mcp_servers().await?;
    servers.sort_by(|one, other| one.name.cmp(&other.name));
    let server = |server: McpServer| {
        let McpProbe {
            status,
            tool_count,
            error,
            ..
        } = server.status;
        let status = match status {
            McpStatus::Connected => Some("connected"),
            McpStatus::AuthNeeded => Some("auth_needed"),
            McpStatus::Failed => Some("failed"),
            McpStatus::Checking => Some("checking"),
            McpStatus::Unknown => None,
        };
        json!({
            "name": server.name,
            "status": status,
            "tool_count": tool_count,
            "error": error,
        })
    };
    let servers: Vec<_> = servers.into_iter().map(server).collect();
    Ok(json!({ "servers": servers }))
}

/// The card with what isn't committed in the session's folder: what is staged
/// and the new files too, and on its server if it works there.
async fn changes(client: &Client, session: &Session) -> Block {
    let no_repository = || {
        notice(
            "Not a git repository",
            "This session's working directory isn't a git repository.",
            Tone::Info,
        )
    };
    let Some(place) = Place::of(session) else {
        return no_repository();
    };
    let on = place.session.as_deref();
    match client.git_diff(&place.folder, Some("working"), on).await {
        Ok(diff) if diff.diff.trim().is_empty() => notice(
            "No changes",
            "The working tree is clean — nothing to diff.",
            Tone::Info,
        ),
        Ok(diff) => {
            let files = diff.diff.lines();
            let files = files.filter(|line| line.starts_with("diff --git ")).count();
            let data = json!({
                "files_changed": files + diff.untracked_left,
                "diff": match diff.diff.char_indices().nth(MOST_OF_DIFF) {
                    Some((end, _)) => format!("{}\n… (diff truncated)", &diff.diff[..end]),
                    None => diff.diff,
                },
            });
            card("diff", data)
        }
        Err(ClientError::Failed(why)) if why.starts_with("Not a git repository") => no_repository(),
        Err(why) => notice("Request failed", &why.to_string(), Tone::Error),
    }
}

/// The notice that a change to the session couldn't be made.
pub(super) fn not_changed(why: &str) -> Block {
    notice("Update failed", why, Tone::Error)
}

fn notice(title: &str, message: &str, tone: Tone) -> Block {
    let tone = match tone {
        Tone::Info => "info",
        Tone::Warn => "warn",
        Tone::Error => "error",
    };
    card(
        "info",
        json!({ "title": title, "message": message, "tone": tone }),
    )
}

fn card(kind: &str, data: Value) -> Block {
    Block::ResourceCard {
        card_kind: kind.to_owned(),
        data,
    }
}
