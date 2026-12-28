//! The models to pick from, by agent and provider (`lib/picker-groups.ts`,
//! `lib/model-resolution.ts`).

use std::collections::{BTreeMap, HashSet};
use std::sync::LazyLock;

use fleetify_client::protocol::{Effort, ListedModel, RoutedTurn, Session};
use regex::Regex;

use super::{Agent, Kind};
use crate::js;

/// A model to pick.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Model {
    pub id: String,
    pub label: String,
    /// Its context window, as it is shown: `200K`, `1M`.
    pub window: Option<String>,
    pub note: Option<String>,
    pub effort: Effort,
    /// Whether its agent uses it when none is picked.
    pub is_default: bool,
    /// Whether it can no longer be used.
    pub is_retired: bool,
    /// The higher, the further up it is listed.
    pub priority: f64,
}

/// The models of an agent or a provider.
#[derive(Debug, Clone, PartialEq)]
pub struct Group {
    pub id: String,
    pub label: String,
    pub subtitle: Option<String>,
    pub models: Vec<Model>,
}

impl Group {
    /// The agent that runs its models.
    pub fn agent(&self) -> &str {
        match self.id.split_once(':') {
            Some(("perplexity", _)) => "perplexity",
            _ => &self.id,
        }
    }

    /// Why `session` can't use its models.
    pub fn lock(&self, session: &Session) -> Option<&'static str> {
        const LINKED: &str = "Started in Claude Code. Start a new session to use another provider.";
        (session.is_linked() && self.agent() != session.tool).then_some(LINKED)
    }

    /// The providers behind an agent that reaches several, each by its ID and
    /// its name: Hermes' models are called `provider:model`. None for an agent
    /// with one.
    pub fn sources(&self) -> Vec<(&str, String)> {
        let mut sources: Vec<(&str, String)> = Vec::new();
        if self.id == "hermes-agent" {
            for model in &self.models {
                let source = source_of(&model.id).unwrap_or_default();
                if !source.is_empty() && sources.iter().all(|(known, _)| *known != source) {
                    sources.push((source, source_name(source)));
                }
            }
        }
        if sources.len() < 2 {
            sources.clear();
        }
        sources
    }

    /// Whether its models can be searched. Those of the agents never are.
    pub fn is_searched(&self) -> bool {
        /// More than fit without much scrolling.
        const MANY: usize = 20;
        let is_agent = CATALOGUED.contains(&&*self.id)
            || ASKED.contains(&&*self.id)
            || self.id == "antigravity-sdk";
        self.models.len() > MANY && !is_agent && self.sources().is_empty()
    }

    /// Where it is listed among the groups for `agents`: a line parts one
    /// section from the next.
    pub fn section(&self, agents: &[Agent]) -> u8 {
        if self.id.starts_with("perplexity:") {
            return 2;
        }
        let is_program = |agent: &Agent| agent.spec.id == self.id && agent.spec.kind == Kind::Cli;
        u8::from(agents.iter().any(is_program))
    }
}

/// The provider in the ID of one of Hermes' models.
pub fn source_of(model: &str) -> Option<&str> {
    model.split_once(':').map(|(source, _)| source)
}

fn source_name(source: &str) -> String {
    let name = match source {
        "copilot" => "Copilot",
        "anthropic" => "Anthropic",
        "openrouter" => "OpenRouter",
        "nous" | "nous-api" => "Nous",
        "openai-codex" => "Codex",
        "gemini-cli" => "Gemini",
        "zai" => "Z.AI",
        "kimi-coding" => "Kimi",
        "minimax" => "MiniMax",
        "nvidia" => "NVIDIA",
        "ollama" | "ollama-cloud" => "Ollama",
        "lmstudio" => "LM Studio",
        other => return js::capitalised(other),
    };
    name.to_owned()
}

/// What each agent and provider said its models are, by its ID.
pub type Found = BTreeMap<String, Vec<Model>>;

/// The agent that stands for "pick one for each message".
pub const AUTO: &str = "auto";

/// The agents whose models come from a shared catalogue, not from the agent
/// itself.
pub const CATALOGUED: &[&str] = &["claude-code", "codex-cli", "kimi-code"];

/// The agents that are started to ask them for their models.
pub const ASKED: &[&str] = &[
    "opencode",
    "grok-build",
    "github-copilot",
    "hermes-agent",
    "kilo-cli",
    "cline-cli",
    "qwen-code",
    "goose",
    "kiro-cli",
    "oh-my-pi",
    "pi-agent",
    "openclaw",
    "antigravity-cli",
];

/// A model that the app knows before anyone is asked.
struct Known {
    id: &'static str,
    label: &'static str,
    window: Option<&'static str>,
}

const fn known(id: &'static str, label: &'static str, window: &'static str) -> Known {
    Known {
        id,
        label,
        window: Some(window),
    }
}

/// The model of a session that leaves the choice to its agent's own settings.
pub const CONFIGURED: &str = "default";

const fn own(label: &'static str) -> Known {
    Known {
        id: CONFIGURED,
        label,
        window: None,
    }
}

const fn bare(id: &'static str, label: &'static str) -> Known {
    Known {
        id,
        label,
        window: None,
    }
}

const KNOWN: &[(&str, &str, &[Known])] = &[
    (
        "claude-code",
        "Claude Code",
        &[
            known("claude-fable-5-2", "Fable 5.2", "1M"),
            known("claude-fable-5-1", "Fable 5.1", "1M"),
            known("claude-fable-5", "Fable 5", "1M"),
            known("claude-opus-5-5", "Opus 5.5", "1M"),
            known("claude-opus-5", "Opus 5", "200K"),
            known("claude-opus-5[1m]", "Opus 5 (1M context)", "1M"),
            known("claude-sonnet-5-5", "Sonnet 5.5", "1M"),
            known("claude-sonnet-5", "Sonnet 5", "1M"),
            known("claude-haiku-5-5", "Haiku 5.5", "1M"),
            known("claude-haiku-4-5-20251001", "Haiku 4.5", "200K"),
            known("claude-opus-4-8", "Opus 4.8", "200K"),
            known("claude-sonnet-4-6", "Sonnet 4.6", "200K"),
        ],
    ),
    (
        "codex-cli",
        "Codex CLI",
        &[
            known("gpt-5.2", "GPT-5.2", "200K"),
            known("gpt-5.4", "GPT-5.4", "200K"),
            known("gpt-5.5", "GPT-5.5", "200K"),
        ],
    ),
    (
        "kimi-code",
        "Kimi Code",
        &[
            known("kimi-k2.6", "Kimi K2.6", "256K"),
            known("kimi-k2.6-thinking", "Kimi K2.6 Thinking", "256K"),
            known("kimi-k2.6-agent", "Kimi K2.6 Agent", "256K"),
        ],
    ),
    (
        "antigravity-cli",
        "Antigravity CLI",
        &[known("default", "Antigravity (configured model)", "1M")],
    ),
    (
        "antigravity-sdk",
        "Antigravity SDK",
        &[
            known("gemini-3.5-flash-medium", "Gemini 3.5 Flash (Medium)", "1M"),
            known("gemini-3.5-flash-high", "Gemini 3.5 Flash (High)", "1M"),
            known("gemini-3.1-pro-low", "Gemini 3.1 Pro (Low)", "1M"),
            known("gemini-3.1-pro-high", "Gemini 3.1 Pro (High)", "1M"),
            known(
                "claude-sonnet-4-6-thinking",
                "Claude Sonnet 4.6 (Thinking)",
                "200K",
            ),
            known(
                "claude-opus-4-6-thinking",
                "Claude Opus 4.6 (Thinking)",
                "200K",
            ),
            known("gpt-oss-120b-medium", "GPT-OSS 120B (Medium)", "128K"),
        ],
    ),
    (
        "opencode",
        "OpenCode",
        &[
            bare("opencode/big-pickle", "Big Pickle"),
            bare("opencode/deepseek-v4.1-flash-free", "DeepSeek V4.1 Flash"),
            bare("opencode/mimo-v2.6-flash-free", "MiMo V2.6 Flash"),
            bare(
                "opencode/nemotron-3.5-super-vl-free",
                "Nemotron 3.5 Super VL",
            ),
        ],
    ),
    (
        "grok-build",
        "Grok Build",
        &[
            known("grok-build-0.1", "Grok Build 0.1", "256K"),
            known("grok-4.3", "Grok 4.3", "1M"),
        ],
    ),
    (
        "hermes-agent",
        "Hermes Agent",
        &[own("Hermes (configured model)")],
    ),
    ("kilo-cli", "Kilo CLI", &[own("Kilo (configured model)")]),
    ("cline-cli", "Cline", &[own("Cline (configured model)")]),
    (
        "qwen-code",
        "Qwen Code",
        &[own("Qwen Code (configured model)")],
    ),
    ("goose", "Goose", &[own("Goose (configured model)")]),
    ("kiro-cli", "Kiro CLI", &[own("Kiro (Auto)")]),
    (
        "oh-my-pi",
        "oh-my-pi",
        &[own("oh-my-pi (configured model)")],
    ),
    ("pi-agent", "Pi", &[own("Pi (configured model)")]),
    (
        "openclaw",
        "OpenClaw",
        &[own("OpenClaw (configured model)")],
    ),
];

/// Providers by the name of their models, where that is shorter.
fn brand(id: &str) -> Option<&'static str> {
    Some(match id {
        "openai" => "OpenAI",
        "deepseek" => "DeepSeek",
        "grok" => "Grok",
        "nvidia-nim" => "NVIDIA",
        "kimi-api" => "Kimi",
        "gemini-api" => "Gemini",
        "perplexity" => "Perplexity",
        "openrouter" => "OpenRouter",
        "ollama" => "Ollama",
        "ollama-cloud" => "Ollama Cloud",
        _ => return None,
    })
}

/// The other companies' models that Perplexity offers: how their IDs start,
/// the group's ID and name, and the provider that offers them itself.
const OVER_PERPLEXITY: &[(&str, &str, &str, &str)] = &[
    ("anthropic/", "claude", "Claude", "anthropic"),
    ("openai/", "gpt", "GPT", "openai"),
    ("google/", "gemini", "Gemini", "gemini-api"),
    ("xai/", "grok", "Grok", "grok"),
];

fn known_of(agent: &str) -> &'static [Known] {
    let list = KNOWN.iter().find(|(id, _, _)| *id == agent);
    list.map_or(&[], |(_, _, models)| models)
}

/// The models of `agent` as the catalogue has them, or else as the app does.
pub(super) fn before_asking(agent: &Agent) -> Vec<Model> {
    let known: Vec<_> = agent.known_models().collect();
    if known.is_empty() {
        known_models(&agent.spec.id)
    } else {
        known
    }
}

fn known_models(agent: &str) -> Vec<Model> {
    let models = known_of(agent).iter().map(|model| Model {
        id: model.id.to_owned(),
        label: model.label.to_owned(),
        window: model.window.map(str::to_owned),
        effort: match (agent, model.id) {
            ("grok-build", "grok-4.3") => Effort::Levels {
                levels: ["none", "low", "medium", "high"]
                    .map(str::to_owned)
                    .to_vec(),
            },
            _ => Effort::Other,
        },
        is_default: matches!(model.id, "claude-opus-5-5" | "kimi-k2.6"),
        is_retired: model.id.starts_with("claude-fable-"),
        ..Model::default()
    });
    models.collect()
}

/// `listed` as models of the agent `id`.
pub fn found(agents: &[Agent], id: &str, listed: Vec<ListedModel>) -> Vec<Model> {
    let agent = agents.iter().find(|agent| agent.spec.id == id);
    let effort = |model: &str| agent.map_or(Effort::Other, |agent| agent.effort(model));
    let models = listed.into_iter().map(|model| Model {
        effort: model.effort.unwrap_or_else(|| effort(&model.id)),
        id: model.id,
        label: model.label,
        window: model.ctx,
        note: model.note,
        is_default: model.default == Some(true),
        is_retired: model.active == Some(false),
        priority: model.priority.unwrap_or_default(),
    });
    models.collect()
}

/// The models to pick from: those of the agents that are on, then of the
/// providers that are. Each lists what it said itself, else what the catalogue
/// knows, else what the app does. "Auto" comes first where `routed` says the
/// app picks one itself.
pub fn groups(agents: &[Agent], found: &Found, routed: bool) -> Vec<Group> {
    let mut groups = Vec::new();
    if routed {
        groups.push(Group {
            id: AUTO.to_owned(),
            label: "Auto".to_owned(),
            subtitle: Some("Best model per message".to_owned()),
            models: Vec::new(),
        });
    }
    let listed = |id: &str| found.get(id).filter(|models| !models.is_empty()).cloned();
    let on = |kind: fn(Kind) -> bool| {
        let agents = agents.iter();
        agents.filter(move |agent| agent.connected && kind(agent.spec.kind))
    };

    let mut has_program = false;
    for agent in on(|kind| kind == Kind::Cli) {
        let id = &agent.spec.id;
        let known = || Some(agent.known_models().collect::<Vec<_>>()).filter(|m| !m.is_empty());
        let models = listed(id).or_else(known);
        groups.push(Group {
            id: id.clone(),
            label: agent.spec.display_name.clone(),
            subtitle: None,
            models: models.unwrap_or_else(|| known_models(id)),
        });
        has_program = true;
    }
    if !has_program {
        groups.extend(KNOWN.iter().map(|(id, label, _)| Group {
            id: (*id).to_owned(),
            label: (*label).to_owned(),
            subtitle: None,
            models: known_models(id),
        }));
    }

    let mut direct = HashSet::new();
    for agent in on(|kind| kind != Kind::Cli) {
        let id = &*agent.spec.id;
        let models = if id == "perplexity" {
            let own = agent.known_models();
            own.filter(|model| !model.id.contains('/')).collect()
        } else {
            listed(id).unwrap_or_else(|| agent.known_models().collect())
        };
        if models.is_empty() {
            continue;
        }
        let label = brand(id).unwrap_or(&agent.spec.display_name);
        groups.push(Group {
            id: id.to_owned(),
            label: label.to_owned(),
            subtitle: None,
            models,
        });
        direct.insert(id);
    }
    let perplexity = agents
        .iter()
        .find(|agent| agent.connected && agent.spec.id == "perplexity");
    for &(prefix, id, label, provider) in OVER_PERPLEXITY {
        let models = perplexity.into_iter().flat_map(Agent::known_models);
        let models: Vec<_> = models.filter(|m| m.id.starts_with(prefix)).collect();
        if models.is_empty() {
            continue;
        }
        let is_direct = direct.contains(provider);
        groups.push(Group {
            id: format!("perplexity:{id}"),
            label: label.to_owned(),
            subtitle: is_direct.then(|| "via Perplexity".to_owned()),
            models,
        });
    }
    for group in &mut groups {
        let by_priority = |a: &Model, b: &Model| b.priority.total_cmp(&a.priority);
        group.models.sort_by(by_priority);
    }
    groups
}

/// The group that the model of a session is picked in.
pub fn group_of<'a>(groups: &'a [Group], agent: &str, model: Option<&str>) -> Option<&'a Group> {
    let group = |id: &str| groups.iter().find(|group| group.id == id);
    if agent == AUTO {
        if let Some(auto) = group(AUTO) {
            return Some(auto);
        }
    }
    let owns =
        |group: &&Group| model.is_some_and(|model| group.models.iter().any(|m| m.id == model));
    let own = groups.iter().filter(|group| group.agent() == agent);
    own.clone()
        .find(owns)
        .or_else(|| groups.iter().find(owns))
        .or_else(|| group(agent))
        .or(groups.first())
}

/// The name of a session's model.
pub fn label(groups: &[Group], agent: &str, model: Option<&str>) -> String {
    if agent == AUTO {
        return "Auto".to_owned();
    }
    let own = groups.iter().find(|group| group.id == agent);
    let Some(model) = model.filter(|model| !model.is_empty()) else {
        let first = own.and_then(|group| {
            let models = &group.models;
            let default = models.iter().find(|model| model.is_default);
            default.or(models.first())
        });
        return first.map_or_else(|| "Auto".to_owned(), |model| model.label.clone());
    };
    let of = |group: &Group| {
        let model = group.models.iter().find(|listed| listed.id == model);
        model.map(|model| model.label.clone())
    };
    let known = known_of(agent).iter().find(|known| known.id == model);
    let listed = match own.and_then(of) {
        Some(label) => Some(label),
        // The agent's own model, by a name that others use too.
        None if known.is_some() && own.is_some() => None,
        None => groups.iter().find_map(of),
    };
    if let Some(label) = listed {
        return label;
    }
    // Two agents may know a model by the same ID; the last one names it.
    let anywhere = || {
        let mut all = KNOWN.iter().rev().flat_map(|(_, _, models)| *models);
        all.find(|known| known.id == model)
    };
    if let Some(known) = known.or_else(anywhere) {
        return known.label.to_owned();
    }
    match model.split_once(':') {
        Some((_, name)) if agent == "hermes-agent" => name.to_owned(),
        _ => named(agent, model),
    }
}

/// A name for a model that nobody lists, from its ID.
fn named(agent: &str, id: &str) -> String {
    if agent == "openai" {
        match id {
            "gpt-4o" => return "GPT-4o".to_owned(),
            "gpt-4o-mini" => return "4o mini".to_owned(),
            _ => {}
        }
    }
    let lower = id.to_lowercase();
    let family = [
        ("fable", "Fable 5"),
        ("opus", "Opus"),
        ("sonnet", "Sonnet 4.6"),
        ("haiku", "Haiku 4.5"),
        ("3.1-pro", "3.1 Pro"),
        ("3-flash", "3 Flash"),
        ("3.1-flash-lite", "3.1 Lite"),
    ];
    if let Some((_, name)) = family.iter().find(|(part, _)| lower.contains(part)) {
        return (*name).to_owned();
    }
    match lower.strip_prefix("gpt-5.") {
        Some(rest) => format!("GPT-5.{}", &id[id.len() - rest.len()..]),
        None => id.to_owned(),
    }
}

/// How many tokens a window written as `200K` or `1M` holds.
fn tokens(window: &str) -> Option<u64> {
    let window: String = window
        .chars()
        .filter(|c| !matches!(c, ',' | '_' | ' '))
        .collect();
    let window = window.to_lowercase();
    let digits = window
        .find(|c: char| !c.is_ascii_digit() && c != '.')
        .unwrap_or(window.len());
    let number: f64 = window[..digits].parse().ok()?;
    let unit = match window[digits..].chars().next() {
        Some('m') => 1e6,
        Some('k') => 1e3,
        _ => 1.0,
    };
    (number.is_finite() && number > 0.0).then(|| (number * unit).round() as u64)
}

/// How many tokens a chat with `agent` on `model` can hold.
pub fn context_window(agents: &[Agent], found: &Found, agent: &str, model: Option<&str>) -> u64 {
    const USUAL: u64 = 200_000;
    static TAG: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"context=([\d.]+\s*[mk]?)").expect("the pattern of a window in an ID")
    });
    static SUFFIX: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\[[^\]]*\]\s*$").expect("the pattern of an ID's suffix"));

    let id = js::trim(model.unwrap_or_default());
    if id.is_empty() {
        return USUAL;
    }
    let lower = id.to_lowercase();
    let tagged = TAG.captures(&lower).and_then(|found| tokens(&found[1]));
    if let Some(tagged) = tagged {
        return tagged;
    }
    if lower.contains("[1m]") {
        return 1_000_000;
    }
    let bare = SUFFIX.replace(id, "");
    let is_it = |other: &str| other == id || other == bare;

    // The agent's own list goes before the others'.
    let own_first = |is_own: bool| u8::from(!is_own);
    let mut lists: Vec<_> = found.iter().collect();
    lists.sort_by_key(|(id, _)| own_first(*id == agent));
    let listed = lists.into_iter().flat_map(|(_, models)| models);
    let listed = listed
        .filter(|model| is_it(&model.id))
        .filter_map(|model| model.window.as_deref());

    let mut tiles: Vec<_> = agents.iter().collect();
    tiles.sort_by_key(|tile| own_first(tile.spec.id == agent));
    let catalogued = tiles.into_iter().flat_map(|tile| &tile.spec.default_models);
    let catalogued = catalogued
        .filter(|model| is_it(&model.id))
        .filter_map(|model| model.context_window.as_deref());

    let mut known: Vec<_> = KNOWN.iter().collect();
    known.sort_by_key(|(id, _, _)| own_first(*id == agent));
    let known = known.into_iter().flat_map(|(_, _, models)| *models);
    let known = known
        .filter(|model| is_it(model.id))
        .filter_map(|model| model.window);

    let mut all = listed.chain(catalogued).chain(known);
    all.find_map(tokens).unwrap_or(USUAL)
}

/// Whether a session's model can be used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Use<'a> {
    Yes,
    /// It is gone, and this one takes its place.
    Instead(&'a str),
}

/// Whether `model` is still among `listed`, what its agent says it has. An
/// agent that said nothing is taken at the session's word.
pub fn usable<'a>(listed: &'a [Model], model: Option<&str>) -> Use<'a> {
    let mut usable = listed.iter().filter(|model| !model.is_retired);
    if model.is_some_and(|id| usable.clone().any(|model| model.id == id)) {
        return Use::Yes;
    }
    let default = usable.clone().find(|model| model.is_default);
    default
        .or_else(|| usable.next())
        .map_or(Use::Yes, |model| Use::Instead(&model.id))
}

/// What a session on "Auto" ran its last turn with, as it shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Routed {
    pub turn: RoutedTurn,
    /// "Auto → Opus 5.5".
    pub model: String,
    pub effort: String,
    /// The same as a sentence.
    pub title: String,
}

impl Routed {
    pub fn of(turn: &RoutedTurn, groups: &[Group]) -> Self {
        let model = label(groups, &turn.agent, Some(&turn.model));
        let given = turn.effort.as_deref().filter(|level| !level.is_empty());
        let effort = given.map_or("Default", effort_label);
        let asked = turn.requested_effort.as_deref();
        let asked = asked.filter(|level| !level.is_empty() && Some(*level) != given);
        let asked = asked.map(|level| format!(" (asked: {})", effort_label(level)));
        Self {
            title: format!(
                "Auto routed the last message to {model} ({}), effort {effort}{}",
                turn.agent,
                asked.unwrap_or_default()
            ),
            model: format!("Auto → {model}"),
            effort: effort.to_owned(),
            turn: turn.clone(),
        }
    }
}

/// How a level of effort is called. The backend and the agents write one of
/// them differently: `extra_high` and `xhigh`.
pub fn effort_label(level: &str) -> &str {
    match level {
        "minimal" => "Minimal",
        "low" => "Low",
        "medium" => "Medium",
        "high" => "High",
        "xhigh" | "extra_high" => "Extra high",
        "max" => "Max",
        "ultra_code" => "Ultracode",
        level => level,
    }
}

/// The levels a session's effort can be set to, as it keeps them.
pub fn efforts(groups: &[Group], agent: &str, model: Option<&str>) -> Vec<String> {
    let kept = |level: &str| match level {
        "xhigh" => "extra_high".to_owned(),
        level => level.to_owned(),
    };
    if agent == AUTO {
        let all = ["low", "medium", "high", "xhigh", "max", "ultra_code"];
        return all.map(kept).to_vec();
    }
    // Two agents may have a model of the same ID, each with levels of its own.
    let own = groups.iter().filter(|group| group.agent() == agent);
    let mut models = own.chain(groups).flat_map(|group| &group.models);
    let model = models.find(|listed| Some(&*listed.id) == model);
    let levels = model.map_or(&[][..], |model| model.effort.levels());
    levels.iter().map(|level| kept(level)).collect()
}

/// The level a step up or down from `effort`: the same at the end.
pub fn step_effort<'a>(levels: &'a [String], effort: &str, up: bool) -> Option<&'a str> {
    const KNOWN: &[&str] = &["low", "medium", "high", "extra_high", "max"];
    let ladder: Vec<_> = levels
        .iter()
        .map(String::as_str)
        .filter(|level| KNOWN.contains(level))
        .collect();
    if ladder.len() < 2 {
        return None;
    }
    let at = ladder.iter().position(|level| *level == effort);
    let at = at.unwrap_or_default();
    let next = if up {
        (at + 1).min(ladder.len() - 1)
    } else {
        at.saturating_sub(1)
    };
    Some(ladder[next]).filter(|level| *level != effort)
}
