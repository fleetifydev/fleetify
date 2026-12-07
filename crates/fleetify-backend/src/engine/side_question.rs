//! A side question: the user asks about a session while its agent may be mid-turn, and the
//! session's own agent answers once, beside the chat, without interrupting it.
//!
//! The answer is a throwaway turn of the same agent (Claude Code, Codex, OpenCode, an ACP
//! agent, an API model…), built here rather than by the session's runtime: it never queues
//! behind the session's turn, never resumes the session's upstream conversation, and nothing
//! of it is stored. What the agent knows of the session is the transcript Fleetify keeps,
//! passed in the prompt.
//!
//! Tools: off wherever the agent allows it (Claude Code `--tools ""`, the API models, which
//! get no tools); elsewhere the agent runs read-only (`plan`) and every permission it asks
//! for is denied. No agent is given MCP servers, Fleet's built-ins included. The prompt
//! tells every agent to answer from the transcript alone.

use super::*;

use crate::bridges::permission::PermissionHandler;

/// The most of the transcript a side question passes on, in characters: the newest part.
const MAX_TRANSCRIPT_CHARS: usize = 80_000;
/// The most messages read for it.
const MAX_MESSAGES: i64 = 400;

/// What every agent is told a side question is.
const SIDE_INSTRUCTIONS: &str =
    "You are answering a side question the user asked about an ongoing \
coding session, while that session's agent may still be working. You are not that session's \
agent and you must not continue its work. Do not use any tools, run commands or read files: \
answer only from the transcript and notes below. If the transcript does not say, say so. \
Answer directly and briefly, in the user's language.";

/// The session's agent, built for one side answer: a fresh conversation under its own id
/// (`side_id`), read-only, every permission prompt denied. `None` (with the reason) for an
/// agent that cannot answer one.
pub(crate) fn side_question_bridge(
    session: &Session,
    cwd: &str,
    side_id: &str,
) -> Result<AnyBridge, String> {
    let deny: PermissionHandler = Arc::new(|_, _| Box::pin(async { false }));
    // The row as a throwaway turn sees it: its own id, no upstream conversation, read-only,
    // no template (whose extra MCP servers and prompt are the session's own work).
    let mut row = session.clone();
    row.id = side_id.to_string();
    row.claude_session_id = None;
    row.permission_mode = "plan".into();
    row.sandbox = None;
    row.agent_template = None;
    let cwd = cwd.to_string();
    let system = Some(SIDE_INSTRUCTIONS.to_string());
    let bridge = match row.tool.as_str() {
        "claude-code" => {
            let mut b = ClaudeBridge::new(side_id.to_string(), cwd);
            b.model_name = row.model_name.clone();
            b.effort = row.effort.clone().unwrap_or_default();
            b.permission_mode = "plan".into();
            b.system_prompt = system;
            b.side_question = true;
            AnyBridge::Claude(Arc::new(b))
        }
        "openai"
        | "anthropic"
        | "deepseek"
        | "grok"
        | "nvidia-nim"
        | "kimi-api"
        | "gemini-api"
        | "ollama"
        | "ollama-cloud"
        | "openrouter"
        | "cloudflare-workers-ai" => {
            let pid = row.tool.as_str();
            let spec = crate::providers::find_provider(pid)
                .ok_or_else(|| format!("No provider `{pid}` is available."))?;
            let model = row.model_name.clone().unwrap_or_else(|| {
                spec.default_models
                    .first()
                    .map(|m| m.id.to_string())
                    .unwrap_or_default()
            });
            let mut b = crate::bridges::openai_compat::OpenAICompatBridge::from_spec(
                spec,
                side_id.to_string(),
                model,
                row.account_id.as_deref(),
            );
            if pid == "cloudflare-workers-ai" {
                b.base_url = cloudflare_base_url()
                    .ok_or_else(|| "Cloudflare Workers AI has no account ID set.".to_string())?;
            }
            if pid == "ollama" {
                b.base_url = ollama_base_url();
            }
            if pid == "ollama-cloud" {
                b.base_url = ollama_cloud_base_url_from_cfg();
            }
            b.system_prompt = system;
            AnyBridge::OpenAICompat(Arc::new(b))
        }
        "perplexity" => {
            let mut b = crate::bridges::perplexity::PerplexityBridge::new(
                side_id.to_string(),
                row.model_name.clone().unwrap_or_else(|| "sonar".into()),
                row.account_id.as_deref(),
            );
            b.system_prompt = system;
            AnyBridge::Perplexity(Arc::new(b))
        }
        "kimi-code" => {
            let mut b = crate::bridges::kimi::KimiBridge::new(
                side_id.to_string(),
                cwd,
                "plan".to_string(),
                row.model_name.clone(),
                false,
                None,
            );
            b.system_prompt = system;
            b.no_mcp = true;
            AnyBridge::Kimi(Arc::new(b.with_permission_handler(deny)))
        }
        "codex-cli" => {
            let mut b = codex_bridge_for(&row, cwd, false);
            b.system_prompt = system;
            b.no_mcp = true;
            AnyBridge::Codex(Arc::new(b.with_permission_handler(deny)))
        }
        "opencode" => {
            let mut b = crate::bridges::opencode::OpenCodeBridge::new(
                side_id.to_string(),
                cwd,
                "plan".to_string(),
                row.model_name.clone(),
                row.effort.clone(),
                false,
                None,
            );
            b.system_prompt = system;
            b.no_mcp = true;
            AnyBridge::OpenCode(Arc::new(b.with_permission_handler(deny)))
        }
        "hermes-agent" => {
            let mut b = crate::bridges::hermes::HermesBridge::new(
                side_id.to_string(),
                cwd,
                "plan".to_string(),
                row.model_name.clone(),
                row.effort.clone(),
                false,
                None,
            );
            b.system_prompt = system;
            b.no_mcp = true;
            AnyBridge::Hermes(Arc::new(b.with_permission_handler(deny)))
        }
        "grok-build" => {
            let mut b = crate::bridges::grok_cli::GrokCliBridge::new(
                side_id.to_string(),
                cwd,
                "plan".to_string(),
                row.model_name.clone(),
                row.effort.clone(),
                false,
                None,
            );
            b.no_mcp = true;
            AnyBridge::GrokCli(Arc::new(b.with_permission_handler(deny)))
        }
        "github-copilot" => AnyBridge::GitHubCopilot(Arc::new(
            crate::bridges::github_copilot::GitHubCopilotBridge::new(
                side_id.to_string(),
                cwd,
                "plan",
                row.model_name.clone(),
                row.effort.clone(),
                None,
            ),
        )),
        "antigravity-sdk" => {
            let mut b = crate::bridges::antigravity_sdk::AntigravitySdkBridge::new(
                side_id.to_string(),
                cwd,
                "plan".to_string(),
                row.model_name.clone(),
                false,
                None,
                system,
            );
            b.no_mcp = true;
            AnyBridge::AntigravitySdk(Arc::new(b))
        }
        tool if crate::bridges::acp_agent::profile(tool).is_some() => {
            let profile = crate::bridges::acp_agent::profile(tool).expect("checked above");
            let mut b = crate::bridges::acp_agent::AcpAgentBridge::new(
                profile,
                side_id.to_string(),
                cwd,
                "plan".to_string(),
                row.model_name.clone(),
                false,
                None,
            );
            b.system_prompt = system;
            b.no_mcp = true;
            AnyBridge::AcpAgent(Arc::new(b.with_permission_handler(deny)))
        }
        "pi-agent" => {
            let mut b =
                crate::bridges::pi::PiBridge::new(side_id.to_string(), cwd, row.model_name.clone());
            b.permission_mode = "plan".into();
            b.system_prompt = system;
            AnyBridge::Pi(Arc::new(b))
        }
        other => return Err(format!("Side questions aren't available for `{other}`.")),
    };
    Ok(bridge)
}

/// The local Ollama daemon a turn talks to: fleet.config.json
/// `providers.ollama_base_url`, else `$OLLAMA_HOST`, else the IPv4 loopback default.
fn ollama_base_url() -> String {
    let configured = std::env::var("FLEETIFY_HOME")
        .ok()
        .and_then(|home| {
            std::fs::read_to_string(std::path::PathBuf::from(home).join("fleet.config.json")).ok()
        })
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .and_then(|cfg| {
            cfg.get("providers")
                .and_then(|p| p.get("ollama_base_url"))
                .and_then(|u| u.as_str())
                .map(String::from)
        });
    fleetify_core::resolve_ollama_base_url(
        configured.as_deref(),
        std::env::var("OLLAMA_HOST").ok().as_deref(),
    )
}

/// The transcript a side question is answered from: the session's summary of what was
/// compacted, then its messages as text, the newest [`MAX_TRANSCRIPT_CHARS`] of them.
pub(crate) async fn side_transcript(pool: &sqlx::SqlitePool, session: &Session) -> String {
    let mut rows: Vec<(String, String)> = sqlx::query_as(
        "SELECT role, content FROM messages WHERE session_id = ? \
         ORDER BY timestamp DESC, rowid DESC LIMIT ?",
    )
    .bind(&session.id)
    .bind(MAX_MESSAGES)
    .fetch_all(pool)
    .await
    .unwrap_or_default();
    rows.reverse();
    let mut text = render_transcript(&rows);
    if text.chars().count() > MAX_TRANSCRIPT_CHARS {
        let total = text.chars().count();
        let tail: String = text.chars().skip(total - MAX_TRANSCRIPT_CHARS).collect();
        text = format!("…[earlier messages left out]…\n\n{tail}");
    }
    match session.compact_summary.as_deref().map(str::trim) {
        Some(summary) if !summary.is_empty() => {
            format!("### SUMMARY OF THE EARLIER CONVERSATION\n{summary}\n\n{text}")
        }
        _ => text,
    }
}

/// Messages (role, content JSON) as `### ROLE` blocks: their text, tool calls with what they
/// were given in short, results cut short, thinking left out.
fn render_transcript(rows: &[(String, String)]) -> String {
    let mut parts = Vec::new();
    for (role, raw) in rows {
        let blocks: Value =
            serde_json::from_str(raw).unwrap_or_else(|_| json!([{ "type": "text", "text": raw }]));
        let Some(arr) = blocks.as_array() else {
            continue;
        };
        let mut out: Vec<String> = Vec::new();
        for b in arr {
            let str_of = |k: &str| b.get(k).and_then(|v| v.as_str()).unwrap_or("").trim();
            match str_of("type") {
                "text" => {
                    let t = str_of("text");
                    if !t.is_empty() {
                        out.push(t.to_string());
                    }
                }
                "tool_use" => {
                    let name = b
                        .get("tool_name")
                        .or_else(|| b.get("name"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("tool");
                    let input = b.get("input").map(|v| v.to_string()).unwrap_or_default();
                    let short: String = input.chars().take(240).collect();
                    out.push(format!("[Tool {name}] {short}"));
                }
                "tool_result" => {
                    let o = str_of("output");
                    let short: String = o.chars().take(600).collect();
                    let more = if o.chars().count() > 600 { "…" } else { "" };
                    out.push(format!("[Result] {short}{more}"));
                }
                "image" => out.push("[Image]".into()),
                _ => {}
            }
        }
        if !out.is_empty() {
            parts.push(format!("### {}\n{}", role.to_uppercase(), out.join("\n")));
        }
    }
    parts.join("\n\n")
}

/// The message a side question sends the agent: the instructions (again, for agents that take
/// no system prompt), the transcript, the side questions asked before and their answers, and
/// the question.
pub(crate) fn side_prompt(
    title: &str,
    transcript: &str,
    earlier: &[(String, String)],
    question: &str,
) -> String {
    let mut p =
        format!("{SIDE_INSTRUCTIONS}\n\n<session title=\"{title}\">\n{transcript}\n</session>\n");
    if !earlier.is_empty() {
        p.push_str("\n<earlier_side_questions>\n");
        for (q, a) in earlier {
            p.push_str(&format!("Q: {q}\nA: {a}\n\n"));
        }
        p.push_str("</earlier_side_questions>\n");
    }
    p.push_str(&format!("\nSide question: {question}"));
    p
}

/// The folder a side answer runs in: the session's own on this machine (its CLAUDE.md and
/// project settings apply), else Fleetify's helper folder, for a session in a container or
/// over SSH: the answer needs no files, and runs on this machine.
pub(crate) fn side_cwd(session: &Session) -> String {
    let dir = session
        .worktree_path
        .clone()
        .filter(|p| !p.is_empty())
        .unwrap_or_else(|| session.project_path.clone());
    let local = matches!(
        crate::services::exec_target::parse(&dir),
        crate::services::exec_target::ExecTarget::Local
    ) && std::path::Path::new(&dir).is_dir();
    if local {
        dir
    } else {
        fleetify_core::helper_cwd::helper_cwd()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or(dir)
    }
}

/// The bridge context of a side answer: the session's account (its env and home), on this
/// machine, with no routing gateway.
pub(crate) async fn side_context(
    st: &AppState,
    session: &Session,
) -> crate::bridges::BridgeContext {
    let pool = &st.auth.pool;
    crate::bridges::BridgeContext {
        account_env: crate::services::accounts::resolve_env(
            pool,
            &session.tool,
            session.account_id.as_deref(),
            session.user_id.as_deref().unwrap_or(""),
        )
        .await,
        home_override: crate::services::accounts::resolve_home(pool, session.account_id.as_deref())
            .await,
        account_id: session.account_id.clone(),
        ..Default::default()
    }
}
